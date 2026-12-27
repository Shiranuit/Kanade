//! The piano roll: the notes of one pattern, with what other tracks play meanwhile faintly behind.

use eframe::egui::{self, *};
use kanade_core::theory::{self, note_name};
use kanade_core::{Bend, Id, Instrument, Note, Pattern, Spot};
use kanade_core::perform::{PLAYERS, Player, perform};

use crate::app::{App, Focus, Shown};
use crate::dialogs::Rename;
use crate::ideas::Within;
use crate::look::*;
use kanade_studio::ideas::Lit;
use crate::timeline::{grid, lines, playhead, snap, travel};
use crate::{comments, sound};

const KEYS: f32 = 54.0;
const RULER: f32 = 38.0;
const FORCE: f32 = 58.0;

pub struct View {
    pub left: f64,
    pub scale: f32,
    /// Points above the shown part, from G9 down.
    pub top: f32,
    pub row: f32,
    /// Chosen notes, as they are now.
    pub chosen: Vec<Note>,
    pub length: f64,
    pub velocity: u8,
    pub fitted: bool,
    /// The lane at the bottom shows how the pattern swells instead of single strengths.
    pub swells: bool,
    /// The point of the swell that is held.
    point: Option<usize>,
    drag: Drag,
    clipboard: Vec<Note>,
    sounding: Option<(Id, u8)>,
}

impl Default for View {
    fn default() -> Self {
        Self { left: 0.0, scale: 40.0, top: 0.0, row: 14.0, chosen: vec![], length: 1.0, velocity: 96, fitted: false, swells: false, point: None, drag: Drag::None, clipboard: vec![], sounding: None }
    }
}

#[derive(Default, Clone)]
enum Drag {
    #[default]
    None,
    Move { notes: Vec<Note>, from: Pos2 },
    Size { notes: Vec<Note>, from: Pos2 },
    Frame { from: Pos2, before: Vec<Note> },
    Erase,
}

/// Swaps some notes for others. Notes are found by value, so an agent's changes in between do no harm.
fn swap(q: &mut Pattern, old: &[Note], new: &[Note]) {
    for o in old {
        if let Some(i) = q.notes.iter().position(|n| n == o) {
            q.notes.swap_remove(i);
        }
    }
    q.notes.extend_from_slice(new);
    q.sort();
}

fn replace(app: &mut App, s: &Shown, label: &str, gesture: Option<&str>, new: Vec<Note>) {
    let v = app.view(s);
    let Some(pattern) = v.pattern else { return };
    let old = std::mem::replace(&mut v.roll.chosen, new.clone());
    if old == new {
        return;
    }
    let change = |p: &mut kanade_core::Project| { swap(p.pattern_mut(pattern)?, &old, &new); Ok(()) };
    match gesture {
        Some(g) => app.drag(s, g, label, change),
        None => app.edit(s, label, change),
    };
}

pub fn keys(app: &mut App, s: &Shown) {
    let tap = |m: Modifiers, k: egui::Key| app.ctx.input_mut(|i| i.consume_key(m, k));
    let (c, sh, n) = (Modifiers::COMMAND, Modifiers::SHIFT, Modifiers::NONE);
    let del = tap(n, egui::Key::Delete) || tap(n, egui::Key::Backspace);
    let (all, twice) = (tap(c, egui::Key::A), tap(c, egui::Key::D));
    let (cut, copy, paste) = app.ctx.input(|i| (i.events.contains(&Event::Cut), i.events.contains(&Event::Copy), i.events.iter().any(|e| matches!(e, Event::Paste(_)))));
    let paste = paste || app.ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::V));
    let up = if tap(sh, egui::Key::ArrowUp) { 12 } else if tap(sh, egui::Key::ArrowDown) { -12 } else if tap(n, egui::Key::ArrowUp) { 1 } else if tap(n, egui::Key::ArrowDown) { -1 } else { 0i32 };
    let side = if tap(n, egui::Key::ArrowRight) { 1.0 } else if tap(n, egui::Key::ArrowLeft) { -1.0 } else { 0.0 };
    let bar = s.p.beats_per_bar as f64;
    let beat = s.status.beat;
    let v = app.view(s);
    let Some(pattern) = v.pattern else { return };
    let Ok(q) = s.p.pattern(pattern) else { return };
    if all { v.roll.chosen = q.notes.clone() }
    let chosen = v.roll.chosen.clone();
    if copy || cut { v.roll.clipboard = chosen.clone() }
    if paste && !v.roll.clipboard.is_empty() {
        let first = v.roll.clipboard.iter().map(|n| n.start).fold(f64::INFINITY, f64::min);
        // At the playhead when it is inside this pattern, else at the left edge.
        let at = position(s, pattern, beat).unwrap_or(v.roll.left);
        let at = (at / bar).floor() * bar;
        let new: Vec<Note> = v.roll.clipboard.iter().map(|n| Note { start: n.start - first + at, ..*n }).collect();
        v.roll.chosen.clear();
        replace(app, s, "Paste notes", None, new);
        return;
    }
    if chosen.is_empty() { return }
    if del || cut { replace(app, s, "Remove notes", None, vec![]) }
    if twice {
        let (a, b) = chosen.iter().fold((f64::INFINITY, 0f64), |m, n| (m.0.min(n.start), m.1.max(n.end())));
        let by = ((b - a) / bar).ceil().max(1.0) * bar;
        app.view(s).roll.chosen.clear();
        replace(app, s, "Repeat notes", None, chosen.iter().map(|n| Note { start: n.start + by, ..*n }).collect());
    }
    if (up != 0 || side != 0.0) && chosen.iter().all(|n| (0..128).contains(&(n.pitch as i32 + up))) {
        let g = grid(app.view(s).roll.scale, bar).min(1.0) * side;
        if chosen.iter().all(|n| n.start + g >= -1e-9) {
            replace(app, s, "Move notes", Some("keys"), chosen.iter().map(|n| Note { pitch: (n.pitch as i32 + up) as u8, start: (n.start + g).max(0.0), ..*n }).collect());
        }
    }
}

/// Where the playhead is inside a pattern, when one of its clips is under it.
fn position(s: &Shown, pattern: Id, beat: f64) -> Option<f64> {
    let q = s.p.pattern(pattern).ok()?;
    let c = s.p.clips.iter().find(|c| c.pattern() == Some(pattern) && beat >= c.start && beat < c.end())?;
    Some((beat - c.start + c.offset) % q.length.max(0.01))
}

/// What other tracks play while this pattern does, counted from its start.
pub fn others(app: &mut App, s: &Shown, q: &Pattern) -> Vec<(Id, Note)> {
    let track = app.player(s);
    let chosen = &app.view(s).clips;
    let here = |c: &&kanade_core::Clip| c.pattern() == Some(q.id);
    let Some(c) = s.p.clips.iter().filter(here).find(|c| chosen.contains(&c.id)).or_else(|| s.p.clips.iter().find(here)) else { return vec![] };
    let from = c.start - c.offset;
    let mute = |t: Id| s.p.track(t).is_ok_and(|t| s.p.is_muted(t));
    s.notes.iter().filter(|(t, n)| Some(*t) != track && n.end() > from && n.start < from + q.length && !mute(*t)).map(|(t, n)| (*t, Note { start: n.start - from, ..*n })).collect()
}

fn black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(rect, 0.0, t.panel);
    let body = Rect::from_min_max(rect.min + vec2(0.0, 42.0), rect.max);
    let channel = app.player(s);
    tools(app, ui, Rect::from_min_max(pos2(rect.left() + 12.0, rect.top() + 7.0), pos2(rect.right() - 14.0, rect.top() + 35.0)), channel, s);
    let pattern = app.view(s).pattern.and_then(|q| s.p.pattern(q).ok()).cloned();
    let Some(channel) = channel else {
        label(ui.painter(), "Notes need a track with an instrument", body.center() - vec2(0.0, 20.0), Align2::CENTER_CENTER, 14.0, false, t.dim, body.width());
        let plus = button(ui, Rect::from_center_size(body.center() + vec2(0.0, 16.0), vec2(150.0, 30.0)), "first track", "Choose a sound", Kind::Accent, 12.5);
        Popup::menu(&plus).width(220.0).show(|ui| sound::choices(app, ui, s, None));
        return;
    };
    let Some(q) = pattern else {
        label(ui.painter(), "This track has no notes yet", body.center() - vec2(0.0, 20.0), Align2::CENTER_CENTER, 14.0, false, t.dim, body.width());
        if button(ui, Rect::from_center_size(body.center() + vec2(0.0, 16.0), vec2(150.0, 30.0)), "first part", "Write some", Kind::Accent, 12.5).clicked() { crate::timeline::new_pattern(app, s, channel, 0.0) }
        return;
    };
    let color = s.p.track(channel).map_or(t.accent, |c| col(c.color));
    // Drums and the like have a thing on every key.
    let sounds = app.side(s, channel, kanade_core::Side::Sound);
    let things = sounds.p.track(channel).ok().and_then(|t| t.instrument()).and_then(|i| if let kanade_core::Instrument::Patch(x) = &**i { kanade_studio::sources::names(x) } else { None });
    let around = others(app, s, &q);
    let bar = s.p.beats_per_bar as f64;
    let ruler = Rect::from_min_max(body.min + vec2(KEYS, 0.0), pos2(body.right(), body.top() + RULER));
    let force = Rect::from_min_max(pos2(ruler.left(), body.bottom() - FORCE), body.max);
    let area = Rect::from_min_max(ruler.left_bottom(), pos2(body.right(), force.top()));
    let keys = Rect::from_min_max(pos2(body.left(), area.top()), pos2(area.left(), area.bottom()));

    let v = &mut app.view(s).roll;
    if !v.fitted {
        v.fitted = true;
        v.chosen.clear();
        v.left = 0.0;
        v.scale = ((area.width() - 30.0) / q.length.max(bar) as f32).clamp(10.0, 110.0);
        let own: Vec<u8> = q.notes.iter().map(|n| n.pitch).collect();
        let middle = if own.is_empty() { 62.0 } else { (*own.iter().min().unwrap_or(&60) as f32 + *own.iter().max().unwrap_or(&60) as f32) / 2.0 };
        v.top = (127.0 - middle) * v.row - area.height() / 2.0;
    }
    if ui.input(|i| i.modifiers.alt) && ui.rect_contains_pointer(body) {
        v.row = (v.row + wheel(ui).y).clamp(6.0, 26.0);
    } else {
        travel(ui, body, &mut v.left, &mut v.scale, (4.0, 400.0), Some(&mut v.top));
    }
    v.top = v.top.clamp(0.0, (128.0 * v.row - area.height()).max(0.0));
    v.chosen.retain(|n| q.notes.contains(n));
    let (left, scale, top, row) = (v.left, v.scale, v.top, v.row);
    let x_of = |b: f64| area.left() + ((b - left) * scale as f64) as f32;
    let y_of = |n: u8| area.top() + (127 - n) as f32 * row - top;
    let beat_at = |x: f32| left + ((x - area.left()) / scale) as f64;
    let pitch_at = |y: f32| (127.0 - ((y - area.top() + top) / row).floor()).clamp(0.0, 127.0) as u8;
    let shape = |n: &Note| Rect::from_min_size(pos2(x_of(n.start), y_of(n.pitch)), vec2((n.length as f32 * scale).max(3.0), row)).shrink2(vec2(0.4, 0.5));

    // --- keys and rows
    let p = ui.painter().with_clip_rect(area);
    p.rect_filled(area, 0.0, lift(t.bg, 3));
    let flats = s.p.key.is_some_and(|k| k.flats());
    let kp = ui.painter().with_clip_rect(keys);
    let kr = ui.interact(keys, ui.scope_id().with("keys"), Sense::click_and_drag());
    let pressed = if kr.is_pointer_button_down_on() { ui.input(|i| i.pointer.latest_pos()).map(|a| pitch_at(a.y)) } else { None };
    let over = ui.input(|i| i.pointer.hover_pos()).filter(|a| area.contains(*a) || keys.contains(*a)).map(|a| pitch_at(a.y));
    for n in pitch_at(area.bottom())..=pitch_at(area.top()) {
        let y = y_of(n);
        let r = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), row));
        let shade = match s.p.key {
            Some(k) if !k.contains(n) => Color32::from_black_alpha(74),
            Some(k) if n % 12 == k.root => alpha(t.accent, 14),
            None if black(n) => Color32::from_black_alpha(56),
            _ => Color32::TRANSPARENT,
        };
        p.rect_filled(r, 0.0, shade);
        p.hline(area.x_range(), y, Stroke::new(1.0, Color32::from_white_alpha(if n % 12 == 11 { 18 } else { 5 })));
        let k = Rect::from_min_size(pos2(keys.left(), y), vec2(KEYS - 1.0, row));
        let white = Color32::from_rgb(206, 203, 198);
        let mut c = if black(n) { Color32::from_rgb(38, 37, 40) } else { white };
        if over == Some(n) { c = mix(c, color, 0.35) }
        if pressed == Some(n) { c = color }
        if black(n) {
            // The white keys meet behind the shorter black one.
            kp.rect_filled(k, 0.0, white);
            kp.hline(k.x_range(), k.center().y, Stroke::new(1.0, Color32::from_rgb(130, 128, 126)));
            kp.rect_filled(Rect::from_min_max(k.min, pos2(k.left() + KEYS * 0.62, k.bottom())), CornerRadius { nw: 0, sw: 0, ne: 2, se: 2 }, c);
        } else {
            kp.rect_filled(k, 0.0, c);
            if matches!(n % 12, 4 | 11) { kp.hline(k.x_range(), k.top(), Stroke::new(1.0, Color32::from_rgb(130, 128, 126))); }
        }
        if n % 12 == 0 || over == Some(n) {
            label(&kp, note_name(n, flats), pos2(if black(n) { k.left() + KEYS * 0.62 - 4.0 } else { k.right() - 5.0 }, k.center().y), Align2::RIGHT_CENTER, (row * 0.78).clamp(8.0, 10.5), n % 12 == 0, if black(n) { t.dim } else { Color32::from_rgb(60, 58, 58) }, 40.0);
        }
    }
    if let (Some(n), Some(l)) = (over, things) {
        let text = l.get(&n).map_or("nothing", String::as_str);
        Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.scope_id().with("thing"), pos2(keys.right() + 4.0, ui.input(|i| i.pointer.hover_pos()).map_or(area.top(), |p| p.y))).show(|ui| ui.label(text));
    }
    press(app, s, pressed.map(|n| (channel, n)));

    let rp = ui.painter().with_clip_rect(ruler);
    rp.rect_filled(ruler, 0.0, mix(t.bg, t.panel, 0.6));
    ui.painter().rect_filled(Rect::from_min_max(body.min, pos2(ruler.left(), ruler.bottom())), 0.0, t.panel);
    lines(&p, Rect::from_min_size(pos2(area.left(), -100.0), vec2(1.0, 1.0)), area, left, scale, bar);
    lines(&rp, ruler, Rect::from_min_max(pos2(ruler.left(), ruler.bottom() - 4.0), ruler.max), left, scale, bar);
    // Drums make no chords.
    let tuned = |t: Id| s.p.track(t).is_ok_and(|t| !t.instrument().is_some_and(|i| i.is_drums()));
    let together: Vec<Note> = q.notes.iter().copied().filter(|_| tuned(channel)).chain(around.iter().filter(|n| tuned(n.0)).map(|n| n.1)).collect();
    for c in theory::chords(&together, q.length, bar) {
        if let Some(ch) = c.chord {
            let numeral = s.p.key.and_then(|k| ch.numeral(k)).map_or(String::new(), |n| format!("  {n}"));
            let outside = s.p.key.is_some_and(|k| !ch.classes().iter().all(|n| k.contains(*n)));
            label(&rp, ch.name(flats) + &numeral, pos2(x_of(c.start) + 5.0, ruler.top() + 10.0), Align2::LEFT_CENTER, 11.0, false, if outside { WARM } else { mix(t.dim, t.text, 0.4) }, ((c.end - c.start) as f32 * scale - 6.0).max(1.0));
        }
    }

    // --- notes
    let chosen = app.view(s).roll.chosen.clone();
    for (k, n) in around.iter().filter(|x| shape(&x.1).intersects(area)) {
        p.rect_filled(shape(n), 2.0, alpha(s.p.track(*k).map_or(t.dim, |c| col(c.color)), 38));
    }
    for n in q.notes.iter() {
        let r = shape(n);
        if !r.intersects(area) { continue; }
        let on = chosen.contains(n);
        let c = mix(mix(color, t.bg, 0.45), color, n.velocity as f32 / 127.0);
        plate(&p, r, 2.5, lift(c, 12), lift(c, -8), Some(if on { Color32::from_rgb(255, 240, 226) } else { mix(c, t.bg, 0.45) }));
        // Outside the key: maybe on purpose, but worth seeing.
        if things.is_none() && s.p.key.is_some_and(|k| !k.contains(n.pitch)) { p.rect_stroke(r, 2.5, Stroke::new(1.6, WARM), StrokeKind::Inside); }
        if row >= 13.0 && r.width() > 26.0 {
            label(&p, things.and_then(|l| l.get(&n.pitch).cloned()).unwrap_or_else(|| note_name(n.pitch, flats)), pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, 8.6, true, Color32::from_black_alpha(180), r.width() - 6.0);
        }
    }
    // What is on trial: new notes are outlined, and what goes is struck out.
    let idea = app.sketch(s);
    let ideas = if s.idea.is_some() { vec![] } else { crate::ideas::within(&app.table(s), &s.p, q.id) };
    if let Some(k) = &idea {
        for (track, n) in &others_of(k, s, &q, channel) { if shape(n).intersects(area) { crate::ideas::dashed(&p, shape(n), alpha(s.p.track(*track).or(k.song.track(*track)).map_or(GOOD, |c| col(c.color)), 110)) } }
        // Notes of the same idea that were switched off one by one can come back.
        for n in offs(&ideas, Some(k), q.id) { if shape(&n).intersects(area) { crate::ideas::dashed(&p, shape(&n), alpha(t.dim, 130)) } }
        if let Some((new, gone)) = k.notes.get(&q.id) {
            for n in gone { crate::ideas::struck(&p, shape(n)) }
            for n in new {
                let r = shape(n);
                if !r.intersects(area) { continue }
                p.rect_filled(r, 2.5, alpha(GOOD, 90));
                crate::ideas::dashed(&p, r, GOOD);
                if row >= 13.0 && r.width() > 26.0 { label(&p, note_name(n.pitch, flats), pos2(r.left() + 4.0, r.center().y), Align2::LEFT_CENTER, 8.6, true, t.text, r.width() - 6.0); }
            }
        }
    }
    // Where the pitch goes, for notes that slide or waver.
    let second = s.p.bpm() / 60.0;
    for n in q.notes.iter().filter(|n| !n.bend.none()) {
        let from = kanade_core::before(n, q.notes.iter()).filter(|_| n.bend.joined).map(|b| b.pitch as f32 + b.bend.to - n.pitch as f32);
        let curve = n.bend.curve(n.length, from, 1.0, second);
        let (x0, x1) = (x_of(n.start), x_of(n.end()));
        if x1 < area.left() || x0 > area.right() { continue }
        let y = y_of(n.pitch) + row / 2.0;
        let count = ((x1 - x0) / 2.0).clamp(8.0, 600.0) as usize;
        let line: Vec<Pos2> = (0..=count).map(|i| { let u = i as f32 / count as f32; pos2(x0 + (x1 - x0) * u, y - curve.at(n.length as f32 * u) * row) }).collect();
        p.line(line.clone(), Stroke::new(3.0, Color32::from_black_alpha(110)));
        p.line(line, Stroke::new(1.5, Color32::from_rgb(255, 244, 232)));
    }
    let end = x_of(q.length);
    p.rect_filled(Rect::from_min_max(pos2(end, area.top()), area.max), 0.0, Color32::from_black_alpha(90));
    let er = ui.interact(Rect::from_center_size(pos2(end, ruler.center().y), vec2(12.0, ruler.height())), ui.scope_id().with("end"), Sense::drag()).on_hover_and_drag_cursor(CursorIcon::ResizeHorizontal).on_hover_text("End of the pattern");
    p.vline(end, area.y_range(), Stroke::new(1.5, if er.hovered() || er.dragged() { t.accent } else { t.line }));
    rp.rect_filled(Rect::from_center_size(pos2(end, ruler.bottom() - 8.0), vec2(4.0, 14.0)), 1.0, t.accent);
    if let (true, Some(at)) = (er.dragged(), er.interact_pointer_pos()) {
        let l = snap(ui, beat_at(at.x), scale, bar).max(grid(scale, bar).min(1.0));
        if l != q.length {
            // Clips that showed the whole pattern keep doing so.
            let whole = q.length;
            app.drag(s, "end", "Change the length of a pattern", |p| {
                p.pattern_mut(q.id)?.length = l;
                p.clips.iter_mut().filter(|c| c.length == whole && c.pattern() == Some(q.id)).for_each(|c| c.length = l);
                Ok(())
            });
        }
    }

    if q.notes.is_empty() {
        let name = s.p.track(channel).map_or("", |c| c.name.as_str());
        label(&p, format!("Click anywhere to write a note for {name}. Up is higher, right is later"), area.center(), Align2::CENTER_CENTER, 13.0, false, t.dim, area.width());
    }

    // --- strength of each note, or how the loudness of all of them moves
    let fp = ui.painter().with_clip_rect(force);
    fp.rect_filled(force, 0.0, lift(t.bg, -2));
    fp.hline(force.x_range(), force.top() + 0.5, Stroke::new(1.0, t.line));
    let side = Rect::from_min_max(pos2(body.left(), force.top()), pos2(force.left(), force.bottom()));
    ui.painter().rect_filled(side, 0.0, t.panel);
    let swells = app.view(s).roll.swells;
    for (i, (name, about)) in [("Strength", "How hard each note is played. Drag across the bars"), ("Loudness", "How the whole pattern swells and fades, even within held notes. It goes wherever the pattern goes")].into_iter().enumerate() {
        let r = Rect::from_min_size(side.min + vec2(0.0, 6.0 + i as f32 * 22.0), vec2(KEYS - 1.0, 20.0));
        let on = swells == (i == 1);
        let x = ui.interact(r, ui.scope_id().with(("lane", i)), Sense::click()).on_hover_text(about);
        label(ui.painter(), name, pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, 9.5, on, if on { t.accent } else if x.hovered() { t.text } else { t.faint }, KEYS - 8.0);
        if x.clicked() { app.view(s).roll.swells = i == 1 }
    }
    if swells { swell(app, ui, force, &q, color, &x_of, &beat_at, s) } else {
        let y_force = |v: u8| force.bottom() - 3.0 - v as f32 / 127.0 * (FORCE - 10.0);
        for n in q.notes.iter() {
            let (x, y) = (x_of(n.start) + 2.0, y_force(n.velocity));
            let c = if chosen.contains(n) { Color32::from_rgb(255, 240, 226) } else { color };
            fp.line_segment([pos2(x, force.bottom()), pos2(x, y)], Stroke::new(2.0, mix(c, t.bg, 0.25)));
            dot(&fp, pos2(x, y), 3.0, c);
        }
        let fr = ui.interact(force, ui.scope_id().with("force"), Sense::click_and_drag());
        if let (true, Some(at)) = (fr.dragged() || fr.is_pointer_button_down_on(), fr.interact_pointer_pos()) {
            app.focus = Focus::Roll;
            let new = (((force.bottom() - 3.0 - at.y) / (FORCE - 10.0)) * 127.0).round().clamp(1.0, 127.0) as u8;
            let last = at - ui.input(|i| i.pointer.delta());
            let (a, b) = (at.x.min(last.x) - 4.0, at.x.max(last.x) + 4.0);
            // Chosen notes come first where several share a place.
            let near: Vec<Note> = q.notes.iter().filter(|n| (a..=b).contains(&(x_of(n.start) + 2.0)) && n.velocity != new).copied().collect();
            let near: Vec<Note> = if near.iter().any(|n| chosen.contains(n)) { near.into_iter().filter(|n| chosen.contains(n)).collect() } else { near };
            if !near.is_empty() {
                app.drag(s, "force", "Change how hard notes are played", |p| {
                    let q = p.pattern_mut(q.id)?;
                    q.notes.iter_mut().filter(|n| near.contains(n)).for_each(|n| n.velocity = new);
                    Ok(())
                });
                let v = &mut app.view(s).roll;
                v.chosen.iter_mut().filter(|n| near.contains(n)).for_each(|n| n.velocity = new);
                v.velocity = new;
            }
        }
    }

    // --- the mouse on the notes
    let r = ui.interact(area, ui.scope_id().with("notes"), Sense::click_and_drag());
    let hit = |at: Pos2| q.notes.iter().rev().find(|n| shape(n).expand2(vec2(1.0, 0.0)).contains(at)).map(|n| { let x = shape(n); (*n, at.x > x.right() - 6f32.min(x.width() * 0.35)) });
    let mut taken = vec![];
    for c in s.p.comments.iter().filter(|c| c.spot.pattern == Some(q.id) && !c.done) {
        let (lo, hi) = c.spot.keys.unwrap_or((0, 127));
        let spot = Rect::from_min_max(pos2(x_of(c.spot.from), y_of(hi)), pos2(x_of(c.spot.to), y_of(lo) + row));
        let at = pos2(spot.left() + 8.0, (spot.top() - 9.0).min(area.bottom() - 9.0).max(area.top() + 9.0));
        if comments::mark(app, ui, &p, at, c, &mut taken, s) { p.rect(spot, 3.0, alpha(t.accent, 30), Stroke::new(1.0, t.accent), StrokeKind::Outside); }
    }
    if let Some(at) = r.hover_pos() {
        match hit(at) {
            Some((_, true)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            Some(_) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            None => {}
        }
    }
    if proposed(app, ui, area, &q, &ideas, idea.as_deref(), &shape, s) { return }
    let (down, up, other, m, at) = ui.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.secondary_down(), i.modifiers, i.pointer.latest_pos()));
    let Some(at) = at else { return };
    if r.contains_pointer() && (down || ui.input(|i| i.pointer.secondary_pressed())) { app.focus = Focus::Roll }
    if r.contains_pointer() && down && r.is_pointer_button_down_on() {
        let found = hit(at);
        let v = &mut app.view(s).roll;
        if m.command && found.is_none() || m.command && !m.shift && found.is_none() {
            v.drag = Drag::Frame { from: at, before: if m.shift { chosen.clone() } else { vec![] } };
        } else if let Some((n, edge)) = found {
            if m.shift || m.command {
                if let Some(i) = v.chosen.iter().position(|x| *x == n) { v.chosen.remove(i); } else { v.chosen.push(n) }
            } else if !v.chosen.contains(&n) {
                v.chosen = vec![n];
            }
            (v.length, v.velocity) = (n.length, n.velocity);
            if v.chosen.contains(&n) {
                let notes = v.chosen.clone();
                v.drag = if edge { Drag::Size { notes, from: at } } else { Drag::Move { notes, from: at } };
            }
        } else {
            // An empty place gets a note, which then follows the mouse until let go.
            let g = grid(scale, bar).min(1.0);
            let start = if m.alt { beat_at(at.x) } else { (beat_at(at.x) / g + 1e-6).floor() * g };
            let n = Note::new(start.max(0.0), v.length, pitch_at(at.y), v.velocity);
            v.chosen.clear();
            v.drag = Drag::Move { notes: vec![n], from: at };
            replace(app, s, "Add a note", Some("notes"), vec![n]);
        }
    }
    if r.contains_pointer() && ui.input(|i| i.pointer.secondary_pressed()) { app.view(s).roll.drag = Drag::Erase }
    let drag = app.view(s).roll.drag.clone();
    let mut heard = None;
    match &drag {
        Drag::Move { notes, from } => {
            let Some(first) = notes.first() else { return };
            let by = if (at.x - from.x).abs() < 3.0 { 0.0 } else { snap(ui, first.start + ((at.x - from.x) / scale) as f64, scale, bar.min(1.0)) - first.start };
            let low = notes.iter().map(|n| n.start).fold(f64::INFINITY, f64::min);
            let by = by.max(-low);
            let (lo, hi) = notes.iter().fold((127, 0), |m, n| (m.0.min(n.pitch as i32), m.1.max(n.pitch as i32)));
            let turn = (pitch_at(at.y) as i32 - pitch_at(from.y) as i32).clamp(-lo, 127 - hi);
            let new: Vec<Note> = notes.iter().map(|n| Note { start: n.start + by, pitch: (n.pitch as i32 + turn) as u8, ..*n }).collect();
            heard = Some((channel, new[0].pitch));
            replace(app, s, "Move notes", Some("notes"), new);
        }
        Drag::Size { notes, from } => {
            let Some(first) = notes.first() else { return };
            let least = if m.alt { 0.02 } else { grid(scale, bar).min(1.0) };
            let by = snap(ui, first.end() + ((at.x - from.x) / scale) as f64, scale, bar.min(1.0)) - first.end();
            let by = if (at.x - from.x).abs() < 3.0 { 0.0 } else { by };
            let new: Vec<Note> = notes.iter().map(|n| Note { length: (n.length + by).max(least.min(n.length)), ..*n }).collect();
            app.view(s).roll.length = new[0].length;
            replace(app, s, "Change how long notes last", Some("notes"), new);
        }
        Drag::Frame { from, before } => {
            let f = Rect::from_two_pos(*from, at);
            p.rect(f, 2.0, alpha(t.accent, 26), Stroke::new(1.0, t.accent), StrokeKind::Inside);
            let mut inside = before.clone();
            inside.extend(q.notes.iter().filter(|n| shape(n).intersects(f) && !before.contains(n)));
            app.view(s).roll.chosen = inside;
        }
        Drag::Erase if other => {
            if let Some((n, _)) = hit(at) {
                app.view(s).roll.chosen.clear();
                app.drag(s, "erase", "Remove notes", |p| { swap(p.pattern_mut(q.id)?, &[n], &[]); Ok(()) });
            }
        }
        _ => {}
    }
    if heard.is_some() { press(app, s, heard) }
    if up || (matches!(drag, Drag::Erase) && !other) {
        app.view(s).roll.drag = Drag::None;
        press(app, s, None);
    }
    let alone = s.status.alone.filter(|a| a.0 == q.id).map(|a| a.1);
    if let Some(b) = alone.or_else(|| position(s, q.id, s.status.beat)) {
        let x = x_of(b);
        if x >= area.left() { playhead(&ui.painter().with_clip_rect(Rect::from_min_max(ruler.min, force.max)), x, ruler.bottom() - 12.0, force.bottom()) }
    }
    let rr = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
    if let (true, Some(at)) = (rr.clicked() || rr.dragged(), rr.interact_pointer_pos())
        && let Some(c) = s.p.clips.iter().find(|c| c.pattern() == Some(q.id)) {
            s.live.seek((c.start - c.offset + snap(ui, beat_at(at.x), scale, bar.min(1.0))).max(0.0));
        }
}

/// What other tracks would play while this pattern does, where that is new.
fn others_of(k: &crate::ideas::Sketch, s: &Shown, q: &Pattern, own: Id) -> Vec<(Id, Note)> {
    let Some(c) = s.p.clips.iter().find(|c| c.pattern() == Some(q.id)) else { return vec![] };
    let from = c.start - c.offset;
    let mut l = vec![];
    for (c, mark) in &k.clips {
        if *mark != crate::ideas::Mark::New || c.track == own || c.end() <= from || c.start >= from + q.length { continue }
        let Some(p) = c.pattern().and_then(|x| k.song.pattern(x).ok()) else { continue };
        let mut notes = vec![];
        kanade_core::midi::place(&p.notes, p.length, c.start - from, c.length, c.offset, &mut notes);
        l.extend(notes.into_iter().map(|n| (c.track, n)));
    }
    l
}

/// New notes of ideas that are only partly on, which are off.
fn offs(ideas: &[Within], k: Option<&crate::ideas::Sketch>, q: Id) -> Vec<Note> {
    let on = k.and_then(|k| k.notes.get(&q));
    ideas.iter().filter(|w| matches!(w.lit, Lit::Some(..))).flat_map(|w| &w.new).filter(|n| !on.is_some_and(|x| x.0.contains(n))).copied().collect()
}

/// Lets the user switch the notes of ideas on and off, together or one by one. Says whether the mouse is busy with that.
fn proposed(app: &mut App, ui: &Ui, area: Rect, q: &Pattern, ideas: &[Within], k: Option<&crate::ideas::Sketch>, shape: &impl Fn(&Note) -> Rect, s: &Shown) -> bool {
    if ideas.is_empty() || !matches!(app.view(s).roll.drag, Drag::None) { return false }
    let mut busy = false;
    let off = offs(ideas, k, q.id);
    for w in ideas.iter().filter(|w| w.lit != Lit::Off) {
        let on = k.and_then(|k| k.notes.get(&q.id));
        let end = w.only_gone().into_iter().filter(|n| on.is_some_and(|x| x.1.contains(n)));
        for (i, (comes, n)) in w.new.iter().map(|n| (true, *n)).chain(end.map(|n| (false, n))).enumerate() {
            let r = shape(&n).intersect(area);
            if !r.is_positive() { continue }
            let x = ui.interact(r, ui.scope_id().with(("on trial", w.idea, i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            busy |= x.hovered() || x.is_pointer_button_down_on();
            let is_off = comes && off.contains(&n);
            if x.clicked() {
                app.turn(s, w.idea, &[if comes { w.single(q.id, Some(n), None) } else { w.single(q.id, None, Some(n)) }], is_off);
                return true;
            }
            x.on_hover_text(format!("{}: {}. Click to {} only this one", w.name, if comes { "a new note" } else { "this note goes" }, if is_off { "enable" } else { "disable" }));
        }
    }
    // Each idea for these notes as a whole.
    let p = ui.painter().with_clip_rect(area);
    let mut y = area.top() + 8.0;
    for w in ideas.iter().take(5) {
        let on = w.lit != Lit::Off;
        let text = format!("{}:  +{} -{} notes", w.name, w.new.len(), w.gone.len());
        let wide = ui.painter().layout_no_wrap(text.clone(), FontId::proportional(12.0 * 1.1), th().text).size().x.min(280.0) + 2.0;
        let r = Rect::from_min_size(pos2(area.right() - wide - 104.0, y), vec2(wide + 94.0, 28.0));
        if r.left() < area.left() || r.bottom() > area.bottom() { break }
        shadow(&p, r, 7.0, 10, 2, 110);
        plate(&p, r, 7.0, lift(th().raised, 12), th().raised, Some(if on { mix(GOOD, th().bg, 0.4) } else { th().line }));
        let cover = ui.interact(r, ui.scope_id().with(("notes on trial", w.idea)), Sense::click());
        label(&p, text, r.left_center() + vec2(10.0, 0.0), Align2::LEFT_CENTER, 12.0, false, if on { th().text } else { th().dim }, wide);
        let b = button(ui, Rect::from_min_size(pos2(r.right() - 78.0, r.top() + 3.0), vec2(74.0, 22.0)), ("turn notes", w.idea), if on { "Disable" } else { "Enable" }, if on { Kind::Plain } else { Kind::Accent }, 11.5).on_hover_text(if on { "Your notes as they are" } else { "Try these notes in your song. Then click a single one to disable only that" });
        if b.clicked() { app.turn(s, w.idea, std::slice::from_ref(&w.part), !on); return true }
        busy |= cover.contains_pointer();
        y += 32.0;
    }
    busy
}

/// Lets a key sound while it is held, one at a time.
fn press(app: &mut App, s: &Shown, new: Option<(Id, u8)>) {
    let held = app.ctx.input(|i| i.pointer.primary_down());
    let v = &mut app.view(s).roll;
    if matches!(v.drag, Drag::Move { .. }) && new.is_none() && v.sounding.is_some() && held {
        return;
    }
    if v.sounding == new { return }
    let old = std::mem::replace(&mut v.sounding, new);
    let velocity = v.velocity as f32 / 127.0;
    if s.status.playing && new.is_some() { v.sounding = None; if let Some((c, n)) = old { s.live.key(c, n, None) } return; }
    if let Some((c, n)) = old { s.live.key(c, n, None) }
    if let Some((c, n)) = new { s.live.key(c, n, Some(velocity)) }
}

fn tools(app: &mut App, ui: &mut Ui, rect: Rect, track: Option<Id>, s: &Shown) {
    let chosen = app.view(s).roll.chosen.clone();
    ui.scope_builder(UiBuilder::new().max_rect(rect).layout(Layout::left_to_right(Align::Center)), |ui| {
        let Some(track) = track else { return };
        let now = app.view(s).pattern.and_then(|q| s.p.pattern(q).ok()).cloned();
        if let Some(q) = &now {
            let on = s.status.playing && s.status.alone.is_some_and(|a| a.0 == q.id);
            let b = Button::new(RichText::new(if on { "      Stop" } else { "      Play" }).color(th().on_accent).family(bold())).fill(th().accent).min_size(vec2(74.0, 26.0));
            let b = ui.add(b).on_hover_text("Hear this pattern alone, again and again (Space)");
            // Drawn, as each system's typefaces show such signs in their own way.
            let c = b.rect.left_center() + vec2(18.0, 0.0);
            if on { flat(ui.painter(), Rect::from_center_size(c, Vec2::splat(9.0)), 1.0, th().on_accent) } else { triangle(ui.painter(), [c + vec2(-4.0, -5.5), c + vec2(-4.0, 5.5), c + vec2(6.0, 0.0)], th().on_accent) }
            if b.clicked() {
                app.focus = Focus::Roll;
                if on { s.live.stop() } else { s.live.play_pattern(q.id, Some(track), 0.0) }
            }
        }
        let name = |t: Id| s.p.track(t).map_or(RichText::new("?"), |t| RichText::new(&t.name).color(mix(col(t.color), Color32::WHITE, 0.35)));
        ComboBox::from_id_salt("track").selected_text(name(track)).width(130.0).height(360.0).truncate().show_ui(ui, |ui| {
            for t in s.p.rows().filter(|t| t.instrument().is_some()) {
                if ui.selectable_label(t.id == track, name(t.id)).clicked() { app.choose(s, t.id) }
            }
            for t in app.sketch(s).iter().flat_map(|k| &k.tracks).filter(|t| t.instrument().is_some()) {
                if ui.selectable_label(false, RichText::new(format!("{} (proposed)", t.name)).color(GOOD)).clicked() { app.choose(s, t.id) }
            }
        }).response.on_hover_text("The track whose notes these are");
        let text = now.as_ref().map_or("No notes".into(), |q| q.name.clone());
        let on = |q: Id| s.p.clips.iter().any(|c| c.track == track && c.pattern() == Some(q));
        let loose = |q: Id| !s.p.clips.iter().any(|c| c.pattern() == Some(q));
        ComboBox::from_id_salt("pattern").selected_text(text).width(150.0).height(360.0).truncate().show_ui(ui, |ui| {
            for q in s.p.patterns.iter().filter(|q| on(q.id) || loose(q.id)) {
                let text = if on(q.id) { q.name.clone() } else { format!("{} (not placed)", q.name) };
                if ui.selectable_label(now.as_ref().is_some_and(|n| n.id == q.id), text).clicked() {
                    let v = app.view(s);
                    (v.pattern, v.roll.fitted) = (Some(q.id), false);
                }
            }
            if ui.selectable_label(false, "+ New part after the others").clicked() {
                let bar = s.p.beats_per_bar as f64;
                let end = s.p.clips.iter().filter(|c| c.track == track).map(|c| c.end()).fold(0.0, f64::max);
                crate::timeline::new_pattern(app, s, track, (end / bar - 1e-6).ceil().max(0.0) * bar);
            }
        }).response.on_hover_text("The part of this track");
        let Some(q) = now else { return };
        if ui.button("Rename").clicked() { app.dialogs.rename = Some(Rename::Pattern(q.id, q.name.clone())) }
        ui.separator();
        // With nothing chosen, these work on every note.
        let scope: Vec<Note> = if chosen.is_empty() { q.notes.clone() } else { chosen.clone() };
        let bar = s.p.beats_per_bar as f64;
        let mut apply: Option<(&str, Vec<Note>)> = None;
        ui.add_enabled_ui(!scope.is_empty(), |ui| {
            if ui.button("Quantize").on_hover_text("Move notes to the lines you see").clicked() {
                let g = grid(app.view(s).roll.scale, bar).min(1.0);
                apply = Some(("Quantize", scope.iter().map(|n| Note { start: (n.start / g).round() * g, ..*n }).collect()));
            }
            let b = ui.button("Perform").on_hover_text("Plays these notes like a person would: phrases that swell and end, strong and weak strokes, and slides that differ. The notes stay the same");
            Popup::menu(&b).show(|ui| {
                let usual = s.p.track(track).map_or(Player::Wind, |t| Player::of(&t.name));
                for (who, name) in PLAYERS {
                    ui.menu_button(if who == usual { format!("{name} (suits this track)") } else { name.to_owned() }, |ui| for (much, how) in [(0.35, "A little"), (0.6, "Naturally"), (1.0, "Very freely")] {
                        if ui.button(how).clicked() {
                            // Each click plays it another way.
                            let seed = s.song.lock().revision() as u32;
                            let (id, all, mut l) = (q.id, chosen.is_empty(), scope.clone());
                            match perform(&mut l, who, much, bar, seed) {
                                Ok((_, swell)) if all => { app.edit(s, "Perform", |p| { let q = p.pattern_mut(id)?; q.notes = l; if !swell.is_empty() { q.set_swell(swell)? } q.sort(); kanade_core::perform::one_vibrato(p, id); Ok(()) }); }
                                Ok(_) => apply = Some(("Perform", l)),
                                Err(e) => app.toast(e.0, true),
                            }
                            ui.close();
                        }
                    });
                }
            });
            if let Some(k) = s.p.key
                && ui.button("Fit to key").on_hover_text(format!("Move notes outside {} to the nearest one inside", k.name())).clicked() {
                    apply = Some(("Fit to key", scope.iter().map(|n| Note { pitch: (0..12i32).flat_map(|d| [n.pitch as i32 - d, n.pitch as i32 + d]).find(|x| (0..128).contains(x) && k.contains(*x as u8)).unwrap_or(n.pitch as i32) as u8, ..*n }).collect()));
                }
            if ui.button("Legato").on_hover_text("Each note lasts until the next one").clicked() {
                let mut starts: Vec<f64> = scope.iter().map(|n| n.start).collect();
                starts.sort_by(f64::total_cmp);
                apply = Some(("Legato", scope.iter().map(|n| Note { length: starts.iter().find(|x| **x > n.start + 1e-6).map_or(n.length, |x| x - n.start), ..*n }).collect()));
            }
        });
        ui.add_enabled_ui(!scope.is_empty(), |ui| {
            let b = ui.button("Slides").on_hover_text("Slides, falls, vibrato and swells: what moves within a note, as in a flute, a voice or a violin");
            Popup::menu(&b).close_behavior(PopupCloseBehavior::CloseOnClickOutside).style(egui::style::StyleModifier::default()).width(330.0).show(|ui| slides(app, ui, track, &scope, chosen.is_empty(), s));
        });
        ui.separator();
        // About ideas one writes in their own panel.
        if s.idea.is_none() && ui.button("Comment").on_hover_text("Leave a remark on the chosen notes, or on this part, for yourself or your assistant").clicked() {
            let spot = if chosen.is_empty() { Spot { tracks: vec![], pattern: Some(q.id), from: 0.0, to: q.length, keys: None } } else {
                let (a, b, lo, hi) = chosen.iter().fold((f64::INFINITY, 0f64, 127, 0), |m, n| (m.0.min(n.start), m.1.max(n.end()), m.2.min(n.pitch), m.3.max(n.pitch)));
                Spot { tracks: vec![], pattern: Some(q.id), from: a, to: b, keys: Some((lo, hi)) }
            };
            comments::start(app, s, spot);
        }
        if let Some((name, new)) = apply {
            app.view(s).roll.chosen = scope;
            replace(app, s, name, None, new);
            if chosen.is_empty() { app.view(s).roll.chosen.clear() }
        }
        ui.label(RichText::new(if chosen.is_empty() { "Click: add   Right-click: remove   Ctrl+drag: choose".to_string() } else { format!("{} chosen", chosen.len()) }).color(th().faint).size(12.0));
    });
}

/// How the pitch of the chosen notes moves.
fn slides(app: &mut App, ui: &mut Ui, track: Id, scope: &[Note], every: bool, s: &Shown) {
    let Some(first) = scope.first() else { return };
    let mut b = first.bend;
    let whom = match scope.len() { 1 => "This note".to_owned(), n if every => format!("All {n} notes"), n => format!("{n} chosen notes") };
    ui.label(RichText::new(whom).family(bold()));
    ui.horizontal(|ui| {
        for (name, about, x) in [
            ("Straight", "No movement", Bend::default()),
            ("Gentle", "A light vibrato on what is held", Bend { vibrato: 15.0, delay: 0.5, ..b }),
            ("Singing", "Slides in a little, then a clear vibrato", Bend { from: -1.0, slide: 0.15, vibrato: 30.0, delay: 0.4, swell: 4.0, ..b }),
            ("Bamboo flute", "Slides up from below, waits, wavers slowly and falls away", Bend { from: -2.0, slide: 0.3, to: -0.7, fall: 0.3, vibrato: 35.0, delay: 1.0, speed: 4.6, swell: 5.0, ..b }),
        ] {
            if ui.button(name).on_hover_text(about).clicked() { b = x }
        }
    });
    ui.checkbox(&mut b.joined, "Goes on from the note before").on_hover_text("One breath: no new beginning, the pitch slides from the note before. That note must reach up to this one");
    Grid::new("slides").num_columns(3).spacing(vec2(10.0, 6.0)).show(ui, |ui| {
        let semitones = |ui: &mut Ui, x: &mut f32| ui.add(DragValue::new(x).range(-24.0..=24.0).speed(0.05).max_decimals(2).suffix(" semitones"));
        let beats = |ui: &mut Ui, x: &mut f32| ui.add(DragValue::new(x).range(0.0..=64.0).speed(0.02).max_decimals(2).suffix(" beats"));
        ui.label("Slides in from").on_hover_text("Below the note when negative");
        ui.add_enabled_ui(!b.joined, |ui| semitones(ui, &mut b.from));
        beats(ui, &mut b.slide).on_hover_text("How long it takes. 0 is a usual quick slide");
        ui.end_row();
        ui.label("Falls away to");
        semitones(ui, &mut b.to);
        beats(ui, &mut b.fall).on_hover_text("How long before its end it leaves the note. 0 is usual");
        ui.end_row();
        ui.label("Vibrato");
        ui.add(DragValue::new(&mut b.vibrato).range(0.0..=400.0).speed(0.5).max_decimals(0).suffix(" % of a semitone")).on_hover_text("15 is gentle, 40 strong");
        beats(ui, &mut b.delay).on_hover_text("How long the note stays still before");
        ui.end_row();
        ui.label("Its speed");
        let mut speed = if b.speed > 0.0 { b.speed } else { kanade_core::bend::SPEED };
        if ui.add(DragValue::new(&mut speed).range(0.5..=12.0).speed(0.02).max_decimals(1).suffix(" a second")).changed() { b.speed = speed }
        ui.end_row();
        ui.label("Swells by").on_hover_text("Long notes that stay equally loud sound electronic");
        ui.add(DragValue::new(&mut b.swell).range(-40.0..=40.0).speed(0.1).max_decimals(1).suffix(" dB")).on_hover_text("Begins so much softer, opens and lets go again. Below 0 it begins strong and sinks");
        ui.end_row();
    });
    if b != first.bend {
        app.view(s).roll.chosen = scope.to_vec();
        // Only what was changed goes to the other notes.
        let old = first.bend;
        let new = scope.iter().map(|n| {
            let mut to = n.bend;
            for (x, old, new) in [(&mut to.from, old.from, b.from), (&mut to.slide, old.slide, b.slide), (&mut to.to, old.to, b.to), (&mut to.fall, old.fall, b.fall), (&mut to.vibrato, old.vibrato, b.vibrato), (&mut to.delay, old.delay, b.delay), (&mut to.speed, old.speed, b.speed), (&mut to.swell, old.swell, b.swell)] {
                if old != new { *x = new }
            }
            if old.joined != b.joined { to.joined = b.joined }
            if b.none() { to = b }
            Note { bend: to, ..*n }
        }).collect();
        replace(app, s, "Let notes slide", Some("bend"), new);
        if every { app.view(s).roll.chosen.clear() }
    }
    if let Some(Instrument::Plugin(r)) = s.p.track(track).ok().and_then(|t| t.instrument()).map(|i| &**i) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Its pitch wheel reaches");
            let mut x = r.wheel;
            if ui.add(DragValue::new(&mut x).range(1.0..=48.0).speed(0.05).max_decimals(0).suffix(" semitones")).changed() {
                app.drag(s, "wheel", "Say how far a pitch wheel reaches", |p| { if let Instrument::Plugin(r) = p.sound_mut(track)? { r.wheel = x.round() } Ok(()) });
            }
        });
        ui.label(RichText::new("Plugins slide by their pitch wheel. This must be the same as in the plugin's own settings; most use 2").color(th().faint).size(11.5));
    }
}

/// The loudest and softest a swell can be drawn, in dB.
const SWELL: (f32, f32) = (-30.0, 9.0);

/// Lets a click add a point to the loudness of a pattern, a drag move one, and a right click take one away.
#[allow(clippy::too_many_arguments)]
fn swell(app: &mut App, ui: &mut Ui, r: Rect, q: &Pattern, color: Color32, x_of: &dyn Fn(f64) -> f32, beat_at: &dyn Fn(f32) -> f64, s: &Shown) {
    let t = th();
    let p = ui.painter().with_clip_rect(r);
    let y_of = |db: f32| r.bottom() - 5.0 - (db.clamp(SWELL.0, SWELL.1) - SWELL.0) / (SWELL.1 - SWELL.0) * (r.height() - 10.0);
    let db_at = |y: f32| (((r.bottom() - 5.0 - y) / (r.height() - 10.0) * (SWELL.1 - SWELL.0) + SWELL.0).clamp(SWELL.0, SWELL.1) * 2.0).round() / 2.0;
    p.hline(r.x_range(), y_of(0.0), Stroke::new(1.0, t.line));
    let x = ui.interact(r, ui.scope_id().with("swell"), Sense::click_and_drag());
    let near = |at: Pos2| q.swell.iter().enumerate().map(|(i, v)| (i, pos2(x_of(v.0), y_of(v.1)).distance(at))).filter(|v| v.1 < 11.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|v| v.0);
    let put = |app: &mut App, l: Vec<(f64, f32)>| app.drag(s, "swell", "Change how a pattern swells", |p| p.pattern_mut(q.id)?.set_swell(l));
    let free = ui.input(|i| i.modifiers.alt);
    let place = |at: Pos2| { let b = beat_at(at.x).clamp(0.0, q.length); (if free { b } else { (b * 4.0).round() / 4.0 }, db_at(at.y)) };
    if q.swell.is_empty() {
        label(&p, "Click to let the pattern swell or fade. The line is its usual loudness", pos2(r.center().x, r.bottom() - 12.0), Align2::CENTER_CENTER, 11.5, false, t.dim, r.width());
    } else {
        let y = |b: f64| y_of(kanade_core::along(&q.swell, b).unwrap_or(0.0));
        let line: Vec<Pos2> = std::iter::once((0.0, y(0.0))).chain(q.swell.iter().map(|v| (v.0, y_of(v.1)))).chain([(q.length.max(q.swell.last().map_or(0.0, |v| v.0)), y(1e9))]).map(|(b, y)| pos2(x_of(b), y)).collect();
        p.add(epaint::PathShape::line(line, Stroke::new(1.8, color)));
        let over = x.hover_pos().and_then(near);
        for (i, v) in q.swell.iter().enumerate() {
            let at = pos2(x_of(v.0), y_of(v.1));
            dot(&p, at, if over == Some(i) { 5.0 } else { 3.6 }, color);
            if over == Some(i) { label(&p, format!("{:+.1} dB", v.1), at + vec2(9.0, if at.y < r.center().y { 9.0 } else { -9.0 }), Align2::LEFT_CENTER, 11.0, false, t.text, 80.0); }
        }
    }
    let Some(at) = x.interact_pointer_pos() else { app.view(s).roll.point = None; return };
    app.focus = Focus::Roll;
    if x.secondary_clicked() {
        if let Some(i) = near(at) { let mut l = q.swell.clone(); l.remove(i); put(app, l); }
        return;
    }
    if !ui.input(|i| i.pointer.primary_down()) { app.view(s).roll.point = None; return }
    let held = app.view(s).roll.point;
    let mut l = q.swell.clone();
    let i = match held {
        Some(i) if i < l.len() => i,
        _ => match near(at) {
            // Taking hold of a point does not move it yet.
            Some(i) => { app.view(s).roll.point = Some(i); return }
            None => { let v = place(at); let i = l.partition_point(|p| p.0 <= v.0); l.insert(i, v); i }
        },
    };
    app.view(s).roll.point = Some(i);
    let mut v = place(at);
    // Points stay in their order.
    if i > 0 { v.0 = v.0.max(l[i - 1].0) }
    if let Some(n) = l.get(i + 1) { v.0 = v.0.min(n.0) }
    if held.is_some() && ui.input(|i| i.pointer.delta() == Vec2::ZERO) { return }
    l[i] = v;
    if l != q.swell { put(app, l); }
}
