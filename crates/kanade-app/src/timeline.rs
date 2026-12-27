//! The song from left to right: tracks, clips, markers and the playhead.

use std::path::PathBuf;

use eframe::egui::{self, *};
use kanade_core::{Clip, Color, Content, Author, Id, Note, PALETTE, Project, Source, Spot, Track, midi};
use kanade_engine::Sample;

use crate::files::FileDialog;
use crate::app::{App, Gift, Focus, Shown, Tab};
use crate::dialogs::Rename;
use crate::look::*;
use crate::{comments, mixer, sound};

pub const HEAD: f32 = 190.0;
const RULER: f32 = 50.0;

#[derive(Default)]
pub enum Drag {
    #[default]
    None,
    Move { clips: Vec<(Id, f64, usize)>, from: Pos2, last: (f64, i64) },
    /// The clips as they were, and whether their beginnings move.
    Trim { clips: Vec<Clip>, head: bool, from: Pos2, last: f64 },
    Frame { from: Pos2 },
    Loop { from: f64 },
}

/// The finest lines that still leave room between them: whole bars down to a 16th.
pub fn grid(scale: f32, bar: f64) -> f64 {
    [0.25, 0.5, 1.0, bar, bar * 2.0, bar * 4.0, bar * 8.0, bar * 16.0].into_iter().find(|g| *g as f32 * scale >= 13.0).unwrap_or(bar * 32.0)
}
pub fn snap(ui: &Ui, beat: f64, scale: f32, bar: f64) -> f64 {
    if ui.input(|i| i.modifiers.alt) {
        return (beat * 960.0).round() / 960.0;
    }
    let g = grid(scale, bar).min(bar);
    (beat / g).round() * g
}

/// Vertical lines and bar numbers. Used by the piano roll as well.
pub fn lines(p: &Painter, ruler: Rect, area: Rect, left: f64, scale: f32, bar: f64) {
    let t = th();
    let g = grid(scale, bar);
    let x = |b: f64| area.left() + ((b - left) * scale as f64) as f32;
    let mut b = (left / g).floor() * g;
    let end = left + (area.width() / scale) as f64;
    while b <= end {
        if b >= 0.0 {
            let on_bar = (b / bar).fract().abs() < 1e-6;
            let strong = (b / (bar * 4.0)).fract().abs() < 1e-6;
            let a = if strong { 26 } else if on_bar { 15 } else { 6 };
            p.vline(x(b), area.y_range(), Stroke::new(1.0, Color32::from_white_alpha(a)));
        }
        b += g;
    }
    // Numbers only as dense as they can be read.
    let step = [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0].into_iter().find(|n| n * bar * scale as f64 >= 38.0).unwrap_or(128.0) * bar;
    let mut b = (left / step).floor() * step;
    while b <= end {
        if b >= 0.0 {
            p.vline(x(b), ruler.bottom() - 9.0..=ruler.bottom(), Stroke::new(1.0, t.line));
            label(p, format!("{:.0}", b / bar + 1.0), pos2(x(b) + 5.0, ruler.bottom() - 8.0), Align2::LEFT_CENTER, 10.5, false, t.dim, 60.0);
        }
        b += step;
    }
}

pub fn playhead(p: &Painter, x: f32, top: f32, bottom: f32) {
    let c = Color32::from_rgb(255, 244, 232);
    p.vline(x, top..=bottom, Stroke::new(1.5, c));
    triangle(p, [pos2(x - 6.0, top), pos2(x + 6.0, top), pos2(x, top + 8.0)], c);
}

/// Steps the wheel and pinch into moving and zooming. Returns true when something moved.
pub fn travel(ui: &Ui, area: Rect, left: &mut f64, scale: &mut f32, limits: (f32, f32), top: Option<&mut f32>) -> bool {
    let Some(at) = ui.input(|i| i.pointer.hover_pos()).filter(|x| area.contains(*x) && ui.rect_contains_pointer(area)) else { return false };
    let (zoom, scroll, middle) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta(), if i.pointer.middle_down() { i.pointer.delta() } else { Vec2::ZERO }));
    let mut moved = false;
    if zoom != 1.0 {
        let beat = *left + ((at.x - area.left()) / *scale) as f64;
        *scale = (*scale * zoom).clamp(limits.0, limits.1);
        *left = beat - ((at.x - area.left()) / *scale) as f64;
        moved = true;
    }
    let mut d = scroll + middle;
    if let Some(top) = top {
        *top -= d.y;
    } else {
        // Nothing to move up or down, so the wheel goes along the song.
        d.x += d.y;
    }
    if d.x != 0.0 {
        *left -= (d.x / *scale) as f64;
        moved = true;
    }
    *left = left.max(0.0);
    moved
}

pub fn keys(app: &mut App, s: &Shown) {
    let (del, all, copy, mute, knife) = app.ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, egui::Key::Delete) || i.consume_key(Modifiers::NONE, egui::Key::Backspace), i.consume_key(Modifiers::COMMAND, egui::Key::A), i.consume_key(Modifiers::COMMAND, egui::Key::D), i.consume_key(Modifiers::NONE, egui::Key::M), i.consume_key(Modifiers::NONE, egui::Key::C)));
    let chosen = app.view(s).clips.clone();
    if let (true, Some((id, beat))) = (knife, app.view(s).under) {
        // One of several chosen clips stands for all of them.
        let ids: Vec<Id> = if chosen.contains(&id) { chosen.iter().copied().collect() } else { vec![id] };
        cut(app, s, &ids, beat);
        return;
    }
    if all {
        app.view(s).clips = s.p.clips.iter().map(|c| c.id).collect();
    }
    if chosen.is_empty() {
        return;
    }
    if del {
        app.edit(s, "Remove clips", |p| { p.remove_clips(&chosen.iter().copied().collect::<Vec<_>>()); Ok(()) });
        app.view(s).clips.clear();
    }
    if copy {
        duplicate(app, s);
    }
    if mute {
        app.edit(s, "Mute clips", |p| {
            let on = p.clips.iter().any(|c| chosen.contains(&c.id) && !c.mute);
            p.clips.iter_mut().filter(|c| chosen.contains(&c.id)).for_each(|c| c.mute = on);
            Ok(())
        });
    }
}

/// Repeats the chosen clips right after themselves.
fn duplicate(app: &mut App, s: &Shown) {
    let chosen = app.view(s).clips.clone();
    let list: Vec<&Clip> = s.p.clips.iter().filter(|c| chosen.contains(&c.id)).collect();
    let from = list.iter().map(|c| c.start).fold(f64::INFINITY, f64::min);
    let by = list.iter().map(|c| c.end()).fold(0.0, f64::max) - from;
    if let Some(new) = app.edit(s, "Repeat clips", |p| copy_clips(p, &chosen.iter().copied().collect::<Vec<_>>(), by)) {
        app.view(s).clips = new.into_iter().collect();
    }
}

/// Ways to get a second track like this one.
pub fn copy_menu(app: &mut App, ui: &mut Ui, s: &Shown, k: &kanade_core::Track) {
    for (text, about, parts) in [("Duplicate the sound", "A new track with the same instrument and effects, and nothing on it. Change it without touching this one", false), ("Duplicate with its parts", "The same, with everything that is placed on it", true)] {
        if ui.button(text).on_hover_text(about).clicked() { copy_track(app, s, k.id, parts); ui.close(); }
    }
}
pub fn copy_track(app: &mut App, s: &Shown, id: Id, parts: bool) -> Option<Id> {
    let new = app.edit(s, "Copy a track", |p| p.copy_track(id, parts))?;
    // The new track is not in `s` yet.
    let now = app.shown_with(Some(new))?;
    app.choose(&now, new);
    Some(new)
}

fn copy_clips(p: &mut Project, ids: &[Id], by: f64) -> kanade_core::Result<Vec<Id>> {
    ids.iter().map(|i| {
        let id = p.copy_clip(*i)?;
        p.clip_mut(id)?.start += by;
        Ok(id)
    }).collect()
}

/// Cuts those of the clips that have the beat inside them, and chooses the pieces after it.
pub fn cut(app: &mut App, s: &Shown, ids: &[Id], beat: f64) {
    let over: Vec<Id> = ids.iter().copied().filter(|i| s.p.clip(*i).is_ok_and(|c| c.start < beat - 1e-6 && c.end() > beat + 1e-6)).collect();
    if over.is_empty() { return }
    if let Some(new) = app.edit(s, "Cut", |p| over.iter().map(|i| p.cut_clip(*i, beat)).collect::<kanade_core::Result<Vec<_>>>()) {
        app.view(s).clips = new.into_iter().collect();
    }
}

/// Moves recordings by at most half a beat, so that their loudest moment falls on one.
pub fn strike(app: &mut App, s: &Shown, ids: &[Id]) {
    let list: Vec<(Id, std::path::PathBuf, f32, bool)> = ids.iter().filter_map(|i| s.p.clip(*i).ok()).filter_map(|c| match &c.content { Content::Audio { path, semitones, reverse, .. } => Some((c.id, path.clone(), *semitones, *reverse)), _ => None }).collect();
    let song = s.song.clone();
    app.work("Listening for the loudest moment", move || {
        let found = list.into_iter().map(|(id, path, semitones, reverse)| Ok((id, kanade_studio::mix::loudest_at(&kanade_engine::Sample::read(&path)?, semitones, reverse)))).collect::<kanade_core::Result<Vec<_>>>()?;
        song.lock().edit(Author::User, "Loudest moment on the beat", |p| {
            for (id, loudest) in &found {
                let clock = p.clock();
                let c = p.clip(*id)?.clone();
                let falls = clock.beat(clock.seconds(c.start) - (clock.seconds(c.start + c.offset) - clock.seconds(c.start)) + loudest);
                let start = kanade_studio::mix::begin_for(p, falls.round().max(1.0), *loudest, c.offset)?;
                p.clip_mut(*id)?.start = start;
            }
            Ok(())
        })
    }, |_, _| ());
}

/// Turns a recording into notes on a new track. The model that hears them is fetched the first time.
fn write_down(app: &mut App, s: &Shown, id: Id, one: bool) {
    let Ok(m) = app.studio.model("basic-pitch").map_err(|e| app.toast(e.0, true)) else { return };
    let song = s.id;
    let go = move |app: &mut App| {
        let studio = app.studio.clone();
        app.work("Writing down the notes", move || studio.write_down(song, &Author::User, id, one), |app, n| app.toast(format!("Wrote down {n} notes on a new track"), false));
    };
    if m.installed { return go(app) }
    app.toast(format!("Fetching {} first ({:.1} MB, by {})", m.name, m.files.iter().map(|f| f.size).sum::<u64>() as f64 / 1e6, m.author), false);
    crate::dialogs::fetch(app, m, go);
}

/// Plays recordings from their end, or from their beginning again. The same stretch of sound stays in place.
pub fn turn(app: &mut App, s: &Shown, ids: &[Id]) {
    app.edit(s, "Play a recording backwards", |p| {
        for i in ids {
            let clock = p.clock();
            let c = p.clip_mut(*i)?;
            let (start, offset, end) = (c.start, c.offset, c.end());
            if let Content::Audio { reverse, seconds, semitones, .. } = &mut c.content {
                *reverse = !*reverse;
                // What was skipped at one end of the file is now skipped at the other.
                let whole = *seconds / 2f64.powf(*semitones as f64 / 12.0);
                let rest = whole - (clock.seconds(end) - clock.seconds(start - offset));
                c.offset = (start - clock.beat(clock.seconds(start) - rest.max(0.0))).max(0.0);
            }
        }
        Ok(())
    });
}

fn clip_color(p: &Project, c: &Clip) -> Color {
    p.track(c.track).map_or(PALETTE[0], |t| t.color)
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    let rect = if app.table(s).offers.is_empty() { rect } else {
        let (line, rest) = rect.split_top_bottom_at_y(rect.top() + 32.0);
        crate::ideas::line(app, ui, line, s);
        rest
    };
    let bar = s.p.beats_per_bar as f64;
    let ruler = Rect::from_min_max(rect.min + vec2(HEAD, 0.0), pos2(rect.right(), rect.top() + RULER));
    let lanes = Rect::from_min_max(pos2(ruler.left(), ruler.bottom()), rect.max);
    let heads = Rect::from_min_max(pos2(rect.left(), ruler.bottom()), pos2(ruler.left(), rect.bottom()));
    let rows: Vec<&Track> = s.p.rows().collect();
    // What is on trial: tracks that are not in the song yet stand below the others.
    let idea = app.sketch(s);
    let coming: &[Track] = idea.as_ref().map_or(&[], |k| &k.tracks);
    let all = (rows.len() + coming.len()) as f32;

    let end = s.p.end().max(idea.as_ref().map_or(0.0, |k| k.song.end())).max(bar * 16.0);
    let v = app.view(s);
    if !v.fitted {
        v.fitted = true;
        v.scale = (lanes.width() / (end + bar) as f32).clamp(1.2, 40.0);
        v.row = ((lanes.height() - 34.0) / all.max(1.0)).clamp(46.0, 69.0);
    }
    let fits = all * v.row + 34.0 <= lanes.height();
    let was = v.left;
    if ui.input(|i| i.modifiers.alt) && ui.rect_contains_pointer(lanes) {
        v.row = (v.row + wheel(ui).y * 6.0).clamp(26.0, 160.0);
    } else {
        let (mut left, mut scale, mut top) = (v.left, v.scale, v.top);
        travel(ui, rect, &mut left, &mut scale, (0.8, 160.0), if fits { None } else { Some(&mut top) });
        (v.left, v.scale, v.top) = (left.min((end - 1.0).max(0.0)), scale, top);
    }
    v.top = v.top.clamp(0.0, (all * v.row + 34.0 - lanes.height()).max(0.0));
    let (mut left, scale, top, row) = (v.left, v.scale, v.top, v.row);
    let by_hand = left != was || ui.input(|i| i.pointer.any_down());
    if app.settings.follow && s.status.playing && !by_hand {
        let span = (lanes.width() / scale) as f64;
        if s.status.beat > left + span * 0.94 || s.status.beat < left {
            left = (s.status.beat - span * 0.06).max(0.0);
            app.view(s).left = left;
        }
    }
    let x_of = |b: f64| lanes.left() + ((b - left) * scale as f64) as f32;
    let beat_at = |x: f32| left + ((x - lanes.left()) / scale) as f64;
    let y_of = |i: usize| lanes.top() + i as f32 * row - top;
    let row_at = |y: f32| ((y - lanes.top() + top) / row).floor() as i64;
    let place = |c: &Clip| {
        let i = rows.iter().position(|t| t.id == c.track).or_else(|| Some(rows.len() + coming.iter().position(|t| t.id == c.track)?)).unwrap_or(0);
        Rect::from_min_max(pos2(x_of(c.start) + 0.5, y_of(i) + 3.0), pos2(x_of(c.end()) - 0.5, y_of(i) + row - 5.0))
    };

    let p = ui.painter().with_clip_rect(lanes);
    let track = app.view(s).track;
    for (i, k) in rows.iter().enumerate() {
        let y = y_of(i);
        p.rect_filled(Rect::from_min_max(pos2(lanes.left(), y), pos2(lanes.right(), y + row - 1.0)), 0.0, lift(t.bg, if k.id == track { 9 } else if i % 2 == 0 { 2 } else { 4 }));
    }
    if let Some(i) = coming.iter().position(|k| k.id == track) {
        let y = y_of(rows.len() + i);
        p.rect_filled(Rect::from_min_max(pos2(lanes.left(), y), pos2(lanes.right(), y + row - 1.0)), 0.0, lift(t.bg, 9));
    }

    // --- ruler
    let rp = ui.painter().with_clip_rect(ruler);
    rp.rect_filled(ruler, 0.0, mix(t.bg, t.panel, 0.6));
    if let Some((a, b)) = s.p.loop_range {
        let r = Rect::from_x_y_ranges(x_of(a)..=x_of(b), ruler.bottom() - 17.0..=ruler.bottom());
        rp.rect_filled(r, 0.0, alpha(t.accent, 60));
        for x in [r.left(), r.right()] { rp.vline(x, r.y_range(), Stroke::new(2.0, t.accent)); }
        p.rect_filled(Rect::from_x_y_ranges(x_of(a)..=x_of(b), lanes.y_range()), 0.0, alpha(t.accent, 9));
    }
    lines(&rp, ruler, Rect::from_min_max(pos2(lanes.left(), ruler.bottom() - 5.0), ruler.max), left, scale, bar);
    lines(&p, Rect::from_min_size(pos2(lanes.left(), -100.0), vec2(1.0, 1.0)), Rect::from_min_max(lanes.min, pos2(lanes.right(), (y_of(rows.len() + coming.len())).min(lanes.bottom()))), left, scale, bar);
    let flats = s.p.key.is_some_and(|k| k.flats());
    for c in s.chords.iter() {
        let (a, b) = (x_of(c.start), x_of(c.end));
        if b < ruler.left() || a > ruler.right() || b - a < 20.0 { continue; }
        if let Some(ch) = c.chord {
            let inside = s.p.key.is_none_or(|k| ch.classes().iter().all(|n| k.contains(*n)));
            // A name that does not fit says less than none.
            let g = rp.layout_no_wrap(ch.name(flats), FontId::proportional(11.5), if inside { mix(t.dim, t.text, 0.4) } else { WARM });
            if g.size().x < b - a - 3.0 { rp.galley(pos2(a + 4.0, ruler.top() + 25.0 - g.size().y / 2.0), g, t.text) }
        }
    }
    crate::sections::marks(&rp, s, ruler, x_of);
    let r = ui.interact(ruler, ui.scope_id().with("ruler"), Sense::click_and_drag());
    if let Some(at) = r.interact_pointer_pos() {
        let beat = snap(ui, beat_at(at.x).max(0.0), scale, bar);
        if r.drag_started() && ui.input(|i| i.modifiers.shift) {
            app.timeline_drag = Drag::Loop { from: beat };
        }
        if let Drag::Loop { from } = app.timeline_drag {
            let (a, b) = (from.min(beat), from.max(beat));
            if b > a { app.drag(s, "loop", "Set the loop", |p| { p.loop_range = Some((a, b)); Ok(()) }); }
        } else if (r.clicked() || r.dragged_by(PointerButton::Primary)) && !r.double_clicked() {
            s.live.seek(beat);
        }
    }
    if r.drag_stopped() { app.timeline_drag = Drag::None }
    let spot = ui.scope_id().with("ruler spot");
    if r.secondary_clicked()
        && let Some(at) = r.interact_pointer_pos() { ui.data_mut(|d| d.insert_temp(spot, beat_at(at.x).max(0.0))); }
    r.context_menu(|ui| {
        let beat = ui.data(|d| d.get_temp::<f64>(spot)).unwrap_or(0.0);
        let near = s.p.markers.iter().rposition(|m| beat >= m.beat - 0.1);
        crate::sections::menu(app, ui, s, beat, near);
        if s.p.loop_range.is_some() && ui.button("Clear the loop").clicked() { app.edit(s, "Clear the loop", |p| { p.loop_range = None; Ok(()) }); ui.close(); }
    });
    r.on_hover_text_at_pointer("Click to move the playhead. Shift+drag sets the loop. Right-click for sections");

    // --- clips
    let chosen = app.view(s).clips.clone();
    let mut hits: Vec<(Rect, &Clip)> = vec![];
    // What is heard decides, also when it is only on trial.
    let heard = idea.as_ref().map_or(&*s.p, |k| &*k.song);
    let single = heard.tracks.iter().any(|t| heard.is_solo(t));
    let quiet = |id: Id| heard.track(id).is_ok_and(|t| heard.is_muted(t) || (single && !heard.is_solo(t)));
    for c in &s.p.clips {
        let r = place(c);
        if !r.intersects(lanes) { continue; }
        hits.push((r, c));
        let silent = c.mute || quiet(c.track);
        draw_clip(app, &p, s, c, r, silent, chosen.contains(&c.id), scale);
    }

    if let Some(k) = &idea { propose(app, &p, s, k, &place, scale, &quiet) }
    // Clips that are only proposed can be looked at, but not moved.
    let offered: Vec<(Rect, &Clip)> = idea.iter().flat_map(|k| &k.clips).filter(|c| c.1 == crate::ideas::Mark::New).map(|c| (place(&c.0), &c.0)).collect();
    let offer = |at: Pos2| offered.iter().rev().find(|h| h.0.contains(at)).map(|h| h.1);

    let r = ui.interact(lanes, ui.scope_id().with("lanes"), Sense::click_and_drag());
    let hit = |at: Pos2| hits.iter().rev().find(|h| h.0.contains(at)).map(|(r, c)| { let e = 7.0_f32.min(r.width() / 4.0); (c.id, if at.x > r.right() - e { 1 } else if at.x < r.left() + e { -1 } else { 0i8 }) });
    if let Some(at) = r.hover_pos()
        && hit(at).is_some_and(|h| h.1 != 0) && matches!(app.timeline_drag, Drag::None) { ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal) }
    if matches!(app.timeline_drag, Drag::Trim { .. }) { ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal) }
    app.view(s).under = r.hover_pos().and_then(|at| Some((hit(at)?.0, snap(ui, beat_at(at.x), scale, bar))));
    let (keep, copying) = ui.input(|i| (i.modifiers.shift || i.modifiers.command, i.modifiers.command));
    if r.clicked() || r.drag_started() || r.secondary_clicked() { app.focus = Focus::Timeline }
    if r.drag_started_by(PointerButton::Primary) {
        let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(lanes.min);
        // Shift chooses a stretch of time, also over clips.
        let free = ui.input(|i| i.modifiers.shift);
        match hit(from).filter(|_| !free) {
            Some((id, edge)) => {
                if !chosen.contains(&id) {
                    let v = app.view(s);
                    if !keep { v.clips.clear() }
                    v.clips.insert(id);
                }
                let mut ids: Vec<Id> = app.view(s).clips.iter().copied().collect();
                if let Some(k) = s.p.clip(id).ok().map(|c| c.track) { app.choose(s, k) }
                if edge != 0 {
                    // The grabbed clip comes first: its edge lands on the grid.
                    ids.sort_by_key(|i| *i != id);
                    app.timeline_drag = Drag::Trim { clips: ids.iter().filter_map(|i| s.p.clip(*i).ok().cloned()).collect(), head: edge < 0, from, last: 0.0 };
                } else {
                    if copying
                        && let Some(new) = app.drag(s, "clips", "Copy clips", |p| copy_clips(p, &ids, 0.0)) {
                            ids = new;
                            app.view(s).clips = ids.iter().copied().collect();
                        }
                    let p = s.song.project();
                    let clips = ids.iter().filter_map(|i| { let c = p.clip(*i).ok()?; Some((*i, c.start, p.rows().position(|t| t.id == c.track)?)) }).collect();
                    app.timeline_drag = Drag::Move { clips, from, last: (0.0, 0) };
                }
            }
            None => { app.view(s).area = None; app.timeline_drag = Drag::Frame { from } }
        }
    }
    if let (true, Some(at)) = (r.dragged_by(PointerButton::Primary), r.interact_pointer_pos()) {
        match std::mem::take(&mut app.timeline_drag) {
            Drag::Move { clips, from, last } => {
                let first = clips.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
                // The first clip lands on the grid, the others keep their distance.
                let by = snap(ui, first + ((at.x - from.x) / scale) as f64, scale, bar).max(0.0) - first;
                let (lowest, highest) = clips.iter().fold((usize::MAX, 0), |m, c| (m.0.min(c.2), m.1.max(c.2)));
                let down = (row_at(at.y) - row_at(from.y)).clamp(-(lowest as i64), rows.len() as i64 - 1 - highest as i64);
                // Notes stay on instruments, and recordings on tracks for recordings.
                let fits = clips.iter().all(|(id, _, k)| s.p.clip(*id).is_ok_and(|c| rows.get((*k as i64 + down) as usize).is_some_and(|t| t.takes(&c.content))));
                let down = if fits { down } else { last.1 };
                if (by, down) != last {
                    app.drag(s, "clips", "Move clips", |p| {
                        for (id, start, track) in &clips {
                            let to = p.rows().nth((*track as i64 + down) as usize).map(|t| t.id);
                            if let (Some(to), Ok(c)) = (to, p.clip_mut(*id)) { (c.start, c.track) = (start + by, to) }
                        }
                        Ok(())
                    });
                }
                app.timeline_drag = Drag::Move { clips, from, last: (by, down) };
            }
            Drag::Trim { clips, head, from, last } => {
                let edge = clips.first().map_or(0.0, |c| if head { c.start } else { c.end() });
                let by = snap(ui, edge + ((at.x - from.x) / scale) as f64, scale, bar) - edge;
                if by != last {
                    let least = grid(scale, bar).min(0.25);
                    app.drag(s, "clips", "Trim clips", |p| {
                        for old in &clips {
                            let whole = old.pattern().and_then(|q| p.pattern(q).ok()).map(|q| q.length);
                            let Ok(c) = p.clip_mut(old.id) else { continue };
                            if head {
                                // A recording has nothing before its beginning; a pattern repeats.
                                let low = if whole.is_some() { -old.start } else { -old.start.min(old.offset) };
                                let by = by.clamp(low, (old.length - least).max(low));
                                (c.start, c.length) = (old.start + by, old.length - by);
                                c.offset = match whole { Some(w) => (old.offset + by).rem_euclid(w.max(0.01)), None => (old.offset + by).max(0.0) };
                            } else {
                                c.length = (old.length + by).max(least.min(old.length));
                            }
                        }
                        Ok(())
                    });
                }
                app.timeline_drag = Drag::Trim { clips, head, from, last: by };
            }
            Drag::Frame { from } => {
                let f = Rect::from_two_pos(from, at);
                p.rect(f, 3.0, alpha(t.accent, 26), Stroke::new(1.0, t.accent), StrokeKind::Inside);
                app.view(s).clips = hits.iter().filter(|h| h.0.intersects(f)).map(|h| h.1.id).chain(if keep { chosen.iter().copied().collect() } else { vec![] }).collect();
                let (a, b) = (snap(ui, beat_at(f.left()).max(0.0), scale, bar), snap(ui, beat_at(f.right()).max(0.0), scale, bar));
                let on: Vec<Id> = rows.iter().enumerate().filter(|(i, _)| y_of(*i) < f.bottom() && y_of(*i) + row > f.top()).map(|x| x.1.id).collect();
                app.view(s).area = (b > a && f.width() > 6.0 && !on.is_empty()).then_some((a, b, on));
                app.timeline_drag = Drag::Frame { from };
            }
            other => app.timeline_drag = other,
        }
    }
    if r.drag_stopped() { app.timeline_drag = Drag::None }
    let here = r.interact_pointer_pos();
    if let (true, Some(at)) = (r.double_clicked(), here) {
        match hit(at) {
            Some((id, _)) => open_clip(app, s, id),
            None if offer(at).is_some() => if let Some(c) = offer(at) { app.open_offered(s, c) },
            None => {
                if let Some(track) = usize::try_from(row_at(at.y)).ok().and_then(|i| rows.get(i)) {
                    let start = (beat_at(at.x) / bar).floor() * bar;
                    if track.instrument().is_some() { new_pattern(app, s, track.id, start) } else { ask_recording(app, track.id, start) }
                }
            }
        }
    } else if let (true, Some(at)) = (r.clicked(), here) {
        app.view(s).area = None;
        let on = hit(at).and_then(|h| s.p.clip(h.0).ok()).map(|c| c.track).or_else(|| usize::try_from(row_at(at.y)).ok().and_then(|i| rows.get(i).copied().or_else(|| coming.get(i - rows.len()))).map(|t| t.id));
        let new = offer(at).filter(|_| hit(at).is_none());
        if let Some(k) = new.map(|c| c.track).or(on) { app.choose(s, k) }
        let v = app.view(s);
        if let Some(q) = new.and_then(|c| c.pattern()) && v.pattern != Some(q) { (v.pattern, v.roll.fitted) = (Some(q), false) }
        match hit(at) {
            Some((id, _)) => {
                if !keep { v.clips.clear() }
                if !v.clips.insert(id) { v.clips.remove(&id); }
                match s.p.clip(id).map(|c| c.pattern()) {
                    Ok(Some(q)) => { if v.pattern != Some(q) { (v.pattern, v.roll.fitted) = (Some(q), false) } }
                    Ok(None) => v.piece = Some(id),
                    Err(_) => {}
                }
            }
            None => v.clips.clear(),
        }
    }
    let spot = ui.scope_id().with("lane spot");
    if let (true, Some(at)) = (r.secondary_clicked(), here) {
        let h = hit(at).map(|h| h.0);
        if let Some(id) = h
            && !chosen.contains(&id) { app.view(s).clips = [id].into() }
        ui.data_mut(|d| d.insert_temp(spot, (h, beat_at(at.x), row_at(at.y))));
        ui.data_mut(|d| d.insert_temp(spot.with("offered"), offer(at).filter(|_| h.is_none()).map(|c| c.id)));
    }
    r.context_menu(|ui| {
        if let Some(c) = ui.data(|d| d.get_temp::<Option<Id>>(spot.with("offered"))).flatten().and_then(|i| offered.iter().find(|c| c.1.id == i)) {
            if ui.button(if c.1.pattern().is_some() { "Open in the piano roll" } else { "Open the recording" }).clicked() { app.open_offered(s, c.1); ui.close(); }
            return;
        }
        let (clip, beat, row) = ui.data(|d| d.get_temp::<(Option<Id>, f64, i64)>(spot)).unwrap_or((None, 0.0, 0));
        menu(app, ui, s, clip, beat, usize::try_from(row).ok().and_then(|i| rows.get(i)).map(|t| t.id), snap(ui, beat, scale, bar));
    });

    // --- things dropped from the browser, the instruments or other programs
    let row_of = |y: f32| row_at(y).clamp(0, rows.len() as i64) as usize;
    if let Some(gift) = r.dnd_hover_payload::<Gift>()
        && let Some(at) = ui.input(|i| i.pointer.hover_pos()) {
            let i = row_of(at.y);
            let lane = Rect::from_min_size(pos2(lanes.left(), y_of(i)), vec2(lanes.width(), row - 1.0));
            p.rect_filled(lane, 0.0, alpha(t.accent, 18));
            let over = hit(at).and_then(|h| s.p.clip(h.0).ok()).filter(|c| c.pattern().is_none());
            let (from, length, text) = match &*gift {
                Gift::Sound(_) => (snap(ui, beat_at(at.x), scale, bar), 8.0 * bar as f32 / 4.0, if rows.get(i).is_some_and(|k| k.source == Source::Recordings) { "Place this sound here".to_string() } else { "Place this sound on a track of its own".to_string() }),
                Gift::Effect(n, _) => match over {
                    Some(c) => (c.start, c.length as f32, format!("{n} for this recording only")),
                    None => (left, 0.0, rows.get(i).map_or("Drop it on a track".into(), |k| format!("{n} changes the sound of {}", k.name))),
                },
                g => match rows.get(i).filter(|k| k.instrument().is_some()) {
                    Some(k) => (left, 0.0, format!("{} takes the place of the sound of {}", g.name(), k.name)),
                    None => ((beat_at(at.x) / bar).floor() * bar, bar as f32 * 4.0, format!("New track with {}", g.name())),
                },
            };
            let x = x_of(from.max(0.0)).max(lanes.left());
            if length > 0.0 { plate(&p, Rect::from_min_size(pos2(x, lane.top() + 3.0), vec2((length * scale).max(60.0), row - 8.0)), 6.0, alpha(t.accent, 90), alpha(t.accent, 60), Some(t.accent)) }
            label(&p, text, pos2(x + 8.0, lane.top() + 14.0), Align2::LEFT_CENTER, 11.5, true, t.text, 320.0);
        }
    let at = ui.input(|i| i.pointer.latest_pos()).filter(|a| lanes.contains(*a)).unwrap_or(lanes.min);
    let start = beat_at(at.x).max(0.0);
    let mut gifts: Vec<Gift> = r.dnd_release_payload::<Gift>().map(|x| (*x).clone()).into_iter().collect();
    gifts.extend(ui.input(|i| i.raw.dropped_files.iter().map(|f| Gift::Sound(f.path().to_path_buf())).collect::<Vec<_>>()));
    for (n, g) in gifts.into_iter().enumerate() {
        let i = row_of(at.y) + n;
        match g {
            Gift::Sound(f) if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("kanade")) => app.open(f),
            Gift::Sound(f) => place_recording(app, s, f, snap(ui, start, scale, bar), i),
            Gift::Effect(name, kind) => match hit(at).and_then(|h| s.p.clip(h.0).ok()).filter(|c| c.pattern().is_none()).map(|c| c.id).or(rows.get(i).map(|k| k.id)) {
                Some(owner) => mixer::add_effect(app, s, owner, &name, kind),
                None => app.toast("Drop effects on a track, or on one recording", true),
            },
            g => sound::take(app, s, g, rows.get(i).copied(), (start / bar).floor() * bar),
        }
    }

    // --- the chosen stretch of time, and comments
    if let Some((a, b, on)) = app.view(s).area.clone() {
        let ys: Vec<f32> = rows.iter().enumerate().filter(|(_, k)| on.contains(&k.id)).map(|(i, _)| y_of(i)).collect();
        if let (Some(top), Some(bottom)) = (ys.first(), ys.last()) {
            let f = Rect::from_min_max(pos2(x_of(a), *top), pos2(x_of(b), bottom + row - 1.0));
            p.rect(f, 3.0, alpha(t.accent, 16), Stroke::new(1.0, mix(t.accent, t.bg, 0.2)), StrokeKind::Inside);
            if matches!(app.timeline_drag, Drag::None) {
                let y = if f.top() - 26.0 > lanes.top() { f.top() - 26.0 } else { (f.bottom() + 3.0).min(lanes.bottom() - 26.0) };
                let x = f.left().clamp(lanes.left() + 4.0, (lanes.right() - 170.0).max(lanes.left() + 4.0));
                let mut c = ui.new_child(UiBuilder::new().max_rect(lanes).id_salt("area"));
                c.set_clip_rect(lanes);
                if button(&c, Rect::from_min_size(pos2(x, y), vec2(84.0, 23.0)), "area comment", "Comment", Kind::Accent, 11.5).on_hover_text("Leave a remark on this part, for yourself or your assistant").clicked() {
                    comments::start(app, s, Spot { tracks: on.clone(), pattern: None, from: a, to: b, keys: None });
                }
                let inside: Vec<Id> = s.p.clips.iter().filter(|c| on.contains(&c.track) && [a, b].iter().any(|x| c.start < x - 1e-6 && c.end() > x + 1e-6)).map(|c| c.id).collect();
                if !inside.is_empty() && button(&c, Rect::from_min_size(pos2(x + 88.0, y), vec2(76.0, 23.0)), "area cut", "Cut out", Kind::Plain, 11.5).on_hover_text("Cuts at both edges, so that this part can be moved or removed on its own").clicked() { cut_out(app, s, (a, b), &on) }
            }
        }
    }
    crate::versions::marks(app, &ui, &p, s, |t| rows.iter().position(|k| k.id == t).map(|i| Rangef::new(y_of(i), y_of(i) + row - 1.0)), x_of);
    let mut taken = vec![];
    for c in s.p.comments.iter().filter(|c| !c.done) {
        let on = &c.spot;
        // A remark on notes shows on the first clip that plays them.
        let (from, to, tracks) = match on.pattern {
            Some(q) => match s.p.clips.iter().filter(|c| c.pattern() == Some(q)).min_by(|a, b| a.start.total_cmp(&b.start)) {
                Some(k) => { let zero = k.start - k.offset; ((zero + on.from).clamp(k.start, k.end()), (zero + on.to).clamp(k.start, k.end()), vec![k.track]) }
                None => continue,
            },
            None => (on.from, on.to, on.tracks.clone()),
        };
        let ys: Vec<f32> = rows.iter().enumerate().filter(|(_, k)| tracks.contains(&k.id)).map(|(i, _)| y_of(i)).collect();
        let hovered = match ys.first() {
            Some(y) => comments::mark(app, ui, &p, pos2(x_of(from) + 11.0, y + row - 14.0), c, &mut taken, s),
            // One on the whole song, or on shared tracks, stands in the ruler.
            None => comments::mark(app, ui, &rp, pos2(x_of(from).max(ruler.left()) + 11.0, ruler.top() + 10.0), c, &mut taken, s),
        };
        if hovered {
            let whole = [lanes.top()];
            for y in if ys.is_empty() { &whole[..] } else { &ys[..] } {
                let h = if ys.is_empty() { lanes.height() } else { row - 1.0 };
                p.rect(Rect::from_min_size(pos2(x_of(from), *y), vec2(((to - from) * scale as f64) as f32, h)), 3.0, alpha(t.accent, 34), Stroke::new(1.0, t.accent), StrokeKind::Inside);
            }
        }
    }
    if rows.is_empty() && coming.is_empty() && !DragAndDrop::has_payload_of_type::<Gift>(ui.ctx()) { begin(app, ui, lanes, s) }

    let x = x_of(s.status.beat);
    if x >= lanes.left() - 1.0 {
        playhead(&ui.painter().with_clip_rect(Rect::from_min_max(ruler.min - vec2(7.0, 0.0), lanes.max)), x, ruler.bottom() - 16.0, lanes.bottom());
    }
    draw_heads(app, ui, heads, rect, s, top, row, idea.as_deref());
}

/// Draws what is on trial: what is new is outlined, and what goes is struck out.
fn propose(app: &App, p: &Painter, s: &Shown, k: &crate::ideas::Sketch, place: &impl Fn(&Clip) -> Rect, scale: f32, quiet: &impl Fn(Id) -> bool) {
    use crate::ideas::{Mark, dashed, struck};
    let there = Shown { p: k.song.clone(), ..s.clone() };
    let mut faint = p.clone();
    faint.multiply_opacity(0.62);
    for (c, mark) in &k.clips {
        let r = place(c);
        if !r.intersects(p.clip_rect()) { continue }
        match mark {
            Mark::New => { draw_clip(app, &faint, &there, c, r, quiet(c.track), false, scale); dashed(p, r, GOOD) }
            Mark::Gone => struck(p, r),
            Mark::Inside => {
                dashed(p, r, GOOD);
                let (new, gone) = c.pattern().and_then(|q| k.notes.get(&q)).map_or((0, 0), |x| (x.0.len(), x.1.len()));
                let w = 74f32.min(r.width() - 4.0);
                if w > 30.0 {
                    let tag = Rect::from_min_size(pos2(r.right() - w - 2.0, r.bottom() - 16.0), vec2(w, 14.0));
                    flat(p, tag, 4.0, mix(GOOD, th().bg, 0.15));
                    label(p, format!("+{new}  -{gone} notes"), tag.center(), Align2::CENTER_CENTER, 9.5, false, th().bg, w - 4.0);
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_heads(app: &mut App, ui: &mut Ui, heads: Rect, rect: Rect, s: &Shown, top: f32, row: f32, idea: Option<&crate::ideas::Sketch>) {
    let t = th();
    ui.painter().rect_filled(Rect::from_min_max(rect.min, pos2(heads.right(), heads.top())), 0.0, t.panel);
    label(ui.painter(), "TRACKS", rect.min + vec2(16.0, RULER / 2.0), Align2::LEFT_CENTER, 10.5, true, t.faint, 100.0);
    let coming: &[Track] = idea.map_or(&[], |k| &k.tracks);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(heads).id_salt("heads"));
    ui.set_clip_rect(heads);
    let p = ui.painter().clone();
    p.rect_filled(heads, 0.0, t.panel);
    let rows: Vec<&Track> = s.p.rows().collect();
    let chosen = app.view(s).track;
    for (i, k) in rows.iter().enumerate() {
        let r = Rect::from_min_size(pos2(heads.left(), heads.top() + i as f32 * row - top), vec2(HEAD, row - 1.0));
        if !r.intersects(heads) { continue; }
        let c = col(k.color);
        let here = k.id == chosen;
        let whole = ui.interact(r, ui.scope_id().with(("head", k.id)), Sense::click());
        p.rect_filled(r, 0.0, if here { mix(c, t.panel, 0.8) } else if whole.hovered() { lift(t.panel, 7) } else { lift(t.panel, 2) });
        p.rect_filled(Rect::from_min_size(r.min, vec2(if here { 6.0 } else { 4.0 }, r.height())), 0.0, c);
        let small = row < 42.0;
        let y = if small { r.center().y } else { r.top() + row * 0.29 };
        let kind = match &k.source { Source::Instrument(i) => match &**i { kanade_core::Instrument::Plugin(x) => x.name.clone(), i => i.kind().to_string() }, _ => "recordings".into() };
        // On trial it may be muted, or gone.
        let there = idea.map(|x| x.song.track(k.id).ok());
        let (gone, mute) = (there == Some(None), there.flatten().map_or(k.mute, |t| t.mute));
        let tags = idea.and_then(|x| x.tags.get(&k.id));
        let name = label(&p, &k.name, pos2(r.left() + 16.0, y), Align2::LEFT_CENTER, 13.0, true, if gone || mute || s.p.is_muted(k) { t.faint } else { t.text }, if small { HEAD - 78.0 } else if tags.is_some() { HEAD * 0.46 } else { HEAD - 60.0 });
        if gone { p.hline(name.x_range(), name.center().y, Stroke::new(1.5, BAD)); }
        let room = r.right() - name.right() - if k.frozen { 34.0 } else { 16.0 };
        match k.layer.and_then(|l| s.p.layer(l).ok()) {
            _ if tags.is_some_and(|l| !l.is_empty()) => if let Some(l) = tags && !small { crate::ideas::tags(&p, pos2(r.right() - 8.0, y), room, l); },
            Some(l) if !small && room > 24.0 => { label(&p, &l.name, pos2(r.right() - 8.0, y), Align2::RIGHT_CENTER, 10.0, true, mix(col(l.color), t.panel, 0.1), room); }
            None if !small && room > 34.0 && !kind.eq_ignore_ascii_case(&k.name) => { label(&p, &kind, pos2(r.right() - 8.0, y), Align2::RIGHT_CENTER, 10.0, false, t.faint, room); }
            _ => {}
        }
        let base = if small { pos2(r.right() - 56.0, r.center().y - 9.0) } else { pos2(r.left() + 16.0, r.top() + row * 0.52) };
        if switch(&ui, Rect::from_min_size(base, vec2(22.0, 18.0)), ("m", k.id), "M", mute, if mute != k.mute { WARM } else { t.accent }).on_hover_text(if mute != k.mute { "Muted on trial. Click to disable that change" } else { "Mute" }).clicked() { app.mute(s, k.id) }
        if switch(&ui, Rect::from_min_size(base + vec2(26.0, 0.0), vec2(22.0, 18.0)), ("s", k.id), "S", k.solo, WARM).on_hover_text("Hear this track alone").clicked() {
            app.solo(s, k.id);
        }
        if k.frozen { crate::layers::flake(&ui, if small { base - vec2(12.0, -9.0) } else { pos2(name.right() + 11.0, y) }, k.id, s) }
        if !small {
            let at = app.side(s, k.id, kanade_core::Side::Level);
            let mut db = at.p.track(k.id).map_or(k.gain_db, |t| t.gain_db);
            let level = app.levels.get(&k.id).map_or(0.0, |l| l.now[0].max(l.now[1]));
            if slider(&ui, ("level", k.id), Rect::from_min_max(base + vec2(54.0, 0.0), pos2(r.right() - 6.0, base.y + 18.0)), &mut db, level, c).changed() {
                app.drag(&at, &format!("gain {}", k.id), &format!("Set the level of {}", k.name), |p| { p.set_level(k.id, db) });
            }
        }
        if whole.clicked() || whole.secondary_clicked() { app.choose(s, k.id) }
        if whole.double_clicked() { app.view(s).tab = Some(Tab::Sound) }
        whole.context_menu(|ui| {
            if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Track(k.id, k.name.clone())); ui.close(); }
            if k.instrument().is_some() { ui.menu_button("Change sound", |ui| sound::choices(app, ui, s, Some(k.id))); }
            crate::layers::menu(app, ui, s, k);
            copy_menu(app, ui, s, k);
            if matches!(k.instrument().map(|i| &**i), Some(kanade_core::Instrument::Patch(_))) && ui.button("Open the sound editor").clicked() { crate::nodes::open(app, s, k.id); ui.close(); }
            if ui.button("Effects...").clicked() { app.view(s).tab = Some(Tab::Mixer); ui.close(); }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for x in PALETTE {
                    let (r, q) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    flat(ui.painter(), r, 4.0, col(x));
                    if q.clicked() { app.edit(s, "Colour a track", |p| { p.track_mut(k.id)?.color = x; Ok(()) }); ui.close(); }
                }
            });
            if i > 0 && ui.button("Move up").clicked() { app.edit(s, "Move a track", |p| p.move_track(k.id, i - 1)); ui.close(); }
            if i + 1 < rows.len() && ui.button("Move down").clicked() { app.edit(s, "Move a track", |p| p.move_track(k.id, i + 1)); ui.close(); }
            if ui.button("Remove").clicked() { app.edit(s, "Remove a track", |p| p.remove_track(k.id)); ui.close(); }
        });
        let about = tags.filter(|l| !l.is_empty()).map_or(String::new(), |l| format!("On trial: {}\n", l.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(", ")));
        whole.on_hover_text(format!("{about}Double-click to change how it sounds"));
    }
    for (i, k) in coming.iter().enumerate() {
        let r = Rect::from_min_size(pos2(heads.left(), heads.top() + (rows.len() + i) as f32 * row - top), vec2(HEAD, row - 1.0));
        if !r.intersects(heads) { continue }
        let (c, here) = (col(k.color), k.id == chosen);
        let whole = ui.interact(r, ui.scope_id().with(("head", k.id)), Sense::click());
        p.rect_filled(r, 0.0, mix(GOOD, t.panel, if here { 0.76 } else if whole.hovered() { 0.84 } else { 0.9 }));
        if here { p.rect_filled(Rect::from_min_size(r.min, vec2(6.0, r.height())), 0.0, c); }
        crate::ideas::dashed(&p, r.shrink(2.0), alpha(GOOD, 150));
        let small = row < 42.0;
        let y = if small { r.center().y } else { r.top() + row * 0.29 };
        label(&p, &k.name, pos2(r.left() + 16.0, y), Align2::LEFT_CENTER, 13.0, true, mix(t.text, t.panel, 0.1), if small { HEAD - 78.0 } else { HEAD - 100.0 });
        if !small { crate::ideas::tags(&p, pos2(r.right() - 8.0, y), 90.0, &[("New track".into(), GOOD)]); }
        let base = if small { pos2(r.right() - 56.0, r.center().y - 9.0) } else { pos2(r.left() + 16.0, r.top() + row * 0.52) };
        for (n, (text, on, color, about)) in [("M", k.mute, t.accent, "Mute it while you try it"), ("S", k.solo, WARM, "Hear this track alone")].into_iter().enumerate() {
            if switch(&ui, Rect::from_min_size(base + vec2(26.0 * n as f32, 0.0), vec2(22.0, 18.0)), (text, k.id), text, on, color).on_hover_text(about).clicked() {
                if n == 1 { app.solo(s, k.id) } else { app.mute(s, k.id) }
            }
        }
        let there = app.on(s, k.id);
        if !small {
            let mut db = k.gain_db;
            let level = app.levels.get(&k.id).map_or(0.0, |l| l.now[0].max(l.now[1]));
            if slider(&ui, ("level", k.id), Rect::from_min_max(base + vec2(54.0, 0.0), pos2(r.right() - 6.0, base.y + 18.0)), &mut db, level, c).changed() {
                app.drag(&there, &format!("gain {}", k.id), &format!("Set the level of {}", k.name), |p| { p.set_level(k.id, db) });
            }
        }
        if whole.clicked() || whole.secondary_clicked() { app.choose(s, k.id) }
        if whole.double_clicked() { app.view(s).tab = Some(Tab::Sound) }
        whole.context_menu(|ui| {
            if k.instrument().is_some() && ui.button("Open in the piano roll").clicked() { app.view(s).tab = Some(Tab::Roll); ui.close(); }
            if matches!(k.instrument().map(|i| &**i), Some(kanade_core::Instrument::Patch(_))) && ui.button("Open the sound editor").clicked() { crate::nodes::open(app, &there, k.id); ui.close(); }
            if ui.button("Effects...").clicked() { app.view(s).tab = Some(Tab::Mixer); ui.close(); }
            if k.instrument().is_some() { ui.menu_button("Change sound", |ui| sound::choices(app, ui, &there, Some(k.id))); }
            if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Track(k.id, k.name.clone())); ui.close(); }
        });
        whole.on_hover_text("Only proposed. Click to see its notes and its sound, double-click to change how it sounds");
    }
    let y = heads.top() + (rows.len() + coming.len()) as f32 * row - top;
    let plus = button(&ui, Rect::from_min_size(pos2(heads.left() + 10.0, y + 5.0), vec2(HEAD - 20.0, 24.0)), "add", "+ Track", Kind::Ghost, 12.0);
    Popup::menu(&plus).width(220.0).show(|ui| sound::choices(app, ui, s, None));
    p.vline(heads.right() - 0.5, heads.y_range(), Stroke::new(1.0, lift(t.bg, -8)));
}

/// What a new song shows: the three steps, and sounds to begin with.
fn begin(app: &mut App, ui: &mut Ui, area: Rect, s: &Shown) {
    let t = th();
    let p = ui.painter().clone();
    let c = area.center() - vec2(0.0, 26.0);
    label(&p, "Begin with a sound", c - vec2(0.0, 56.0), Align2::CENTER_CENTER, 18.0, true, t.text, area.width());
    label(&p, "1  Choose a sound      2  Write notes      3  Press Space to hear it", c - vec2(0.0, 28.0), Align2::CENTER_CENTER, 12.5, false, t.dim, area.width());
    let cards = [("Kanade synth", "Ready at once"), ("Plugin", "Your VST instruments"), ("SoundFont", "A file of instruments"), ("Drums", "From sound files"), ("Sound file", "Cut and arrange it"), ("Record", "From your microphone")];
    let across = ((area.width() - 20.0) / 158.0).floor().clamp(1.0, 6.0) as usize;
    let across = if across < 6 { across.min(3) } else { 6 };
    for (i, (name, about)) in cards.into_iter().enumerate() {
        let (x, y) = ((i % across) as f32 - (across as f32 - 1.0) / 2.0, (i / across) as f32);
        let r = Rect::from_center_size(c + vec2(x * 158.0, 26.0 + y * 66.0), vec2(150.0, 58.0));
        if !area.contains_rect(r) { continue; }
        let b = ui.interact(r, ui.scope_id().with(("begin", i)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let hot = if b.hovered() { 12 } else { 0 };
        plate(&p, r, 9.0, lift(t.raised, 6 + hot), lift(t.raised, hot), Some(if b.hovered() || i == 0 { mix(t.accent, t.bg, 0.3) } else { t.line }));
        label(&p, name, r.center() - vec2(0.0, 9.0), Align2::CENTER_CENTER, 13.5, true, t.text, 140.0);
        label(&p, about, r.center() + vec2(0.0, 11.0), Align2::CENTER_CENTER, 11.0, false, t.dim, 140.0);
        if i == 1 { Popup::menu(&b).width(240.0).show(|ui| sound::plugins(app, ui, s, None)); }
        if !b.clicked() { continue; }
        match i {
            0 => sound::add(app, s, "Synth", kanade_core::Instrument::Synth(Default::default())),
            2 => sound::ask_font(app, None),
            3 => sound::ask_drums(app, None),
            4 => ask_recording(app, 0, 0.0),
            5 => app.record(s, Some(0.0)),
            _ => {}
        }
    }
}

/// Cuts clips on some tracks at both edges of a stretch of time, and chooses what lies inside.
fn cut_out(app: &mut App, s: &Shown, (a, b): (f64, f64), on: &[Id]) {
    let inside = app.edit(s, "Cut out", |p| {
        for x in [a, b] {
            let over: Vec<Id> = p.clips.iter().filter(|c| on.contains(&c.track) && c.start < x - 1e-6 && c.end() > x + 1e-6).map(|c| c.id).collect();
            for i in over { p.cut_clip(i, x)?; }
        }
        Ok(p.clips.iter().filter(|c| on.contains(&c.track) && c.start >= a - 1e-6 && c.end() <= b + 1e-6).map(|c| c.id).collect())
    });
    if let Some(ids) = inside { let v = app.view(s); (v.clips, v.area) = (ids, None) }
}

fn draw_clip(app: &App, p: &Painter, s: &Shown, c: &Clip, r: Rect, silent: bool, chosen: bool, scale: f32) {
    let t = th();
    let mut color = col(clip_color(&s.p, c));
    if silent { color = mix(color, lift(t.line, 14), 0.78) }
    shadow(p, r, 6.0, 6, 2, 100);
    plate(p, r, 6.0, mix(color, t.bg, 0.58), mix(color, t.bg, 0.70), Some(if chosen { Color32::from_rgb(255, 238, 222) } else { mix(color, t.bg, 0.30) }));
    // Many tracks make low rows. The name stays, in less room.
    let (title, size) = if r.height() > 40.0 { (16.0, 11.0) } else if r.height() > 25.0 { (12.0, 9.5) } else { (0.0, 9.0) };
    let edge = if title == 16.0 { 5.0 } else { 3.0 };
    let name = match &c.content {
        Content::Pattern { pattern } => s.p.pattern(*pattern).map_or(String::new(), |q| q.name.clone()),
        Content::Audio { path, reverse, effects, .. } => format!("{}{}{}", path.file_stem().unwrap_or_default().to_string_lossy(), if *reverse { "  \u{25c0}" } else { "" }, if effects.is_empty() { "" } else { "  +fx" }),
    };
    if title > 0.0 && r.width() > 8.0 {
        plate(p, Rect::from_min_size(r.min + Vec2::splat(1.0), vec2(r.width() - 2.0, title)), 5.0, mix(color, t.bg, 0.16), mix(color, t.bg, 0.24), None);
        if r.width() > 22.0 { label(p, &name, r.min + vec2(7.0, 1.0 + title / 2.0), Align2::LEFT_CENTER, size, true, Color32::from_rgb(20, 17, 17), r.width() - 12.0); }
    }
    let inside = Rect::from_min_max(r.min + vec2(1.0, title + edge), r.max - vec2(1.0, edge));
    let q = p.with_clip_rect(inside.intersect(p.clip_rect()));
    // The lowest rows have no room above the notes, so there it stands behind them.
    if title == 0.0 && r.width() > 22.0 { label(p, &name, pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, size, true, mix(color, Color32::WHITE, 0.25), r.width() - 12.0); }
    let ink = mix(color, Color32::WHITE, 0.34);
    match &c.content {
        Content::Pattern { pattern } => {
            let Ok(pat) = s.p.pattern(*pattern) else { return };
            if pat.notes.is_empty() { return; }
            let (lo, hi) = pat.notes.iter().fold((127u8, 0u8), |m, n| (m.0.min(n.pitch), m.1.max(n.pitch)));
            // At least an octave, so a single repeated note does not fill the clip.
            let spare = (12.0 - (hi - lo) as f32).max(0.0) / 2.0;
            let (lo, span) = (lo as f32 - spare, (hi - lo) as f32 + spare * 2.0);
            let thick = (inside.height() / (span + 1.0)).clamp(1.6, 4.0);
            let mut notes: Vec<Note> = vec![];
            midi::place(&pat.notes, pat.length, 0.0, c.length, c.offset, &mut notes);
            for n in notes {
                let x = r.left() + n.start as f32 * scale;
                let w = (n.length as f32 * scale - 0.8).max(1.2);
                if x > q.clip_rect().right() || x + w < q.clip_rect().left() { continue; }
                let y = inside.bottom() - thick - (n.pitch as f32 - lo) / span * (inside.height() - thick);
                q.rect_filled(Rect::from_min_size(pos2(x, y), vec2(w, thick)), if thick > 2.4 { 1.0 } else { 0.0 }, mix(color, ink, 0.4 + n.velocity as f32 / 211.0));
            }
            // Where the pattern starts again.
            let mut b = pat.length - c.offset % pat.length.max(0.01);
            while b < c.length - 0.01 && pat.length as f32 * scale > 6.0 {
                q.vline(r.left() + b as f32 * scale, inside.y_range(), Stroke::new(1.0, mix(color, t.bg, 0.3)));
                b += pat.length;
            }
        }
        Content::Audio { path, seconds, gain_db, fade_in, fade_out, semitones, reverse, .. } => {
            let mid = inside.center().y;
            let Some(peaks) = app.wave(path) else {
                q.hline(inside.x_range(), mid, Stroke::new(1.0, ink));
                return;
            };
            if peaks.is_empty() { label(&q, "The file is missing", inside.center(), Align2::CENTER_CENTER, 11.0, false, BAD, inside.width()); return; }
            let half = inside.height() / 2.0 * kanade_engine::gain(*gain_db).min(2.0);
            let speed = 2f64.powf(*semitones as f64 / 12.0);
            let begin = s.clock.seconds(c.start - c.offset);
            let (a, b) = (inside.left().max(q.clip_rect().left()), inside.right().min(q.clip_rect().right()));
            let mut mesh = Mesh::default();
            let mut x = a.floor();
            let mut last = 0usize;
            while x <= b {
                let beat = (x - r.left()) as f64 / scale as f64;
                let i = (((s.clock.seconds(c.start + beat) - begin) * speed / seconds) * peaks.len() as f64).max(0.0) as usize;
                if i >= peaks.len() { break; }
                let (lo, hi) = { let from = last.min(i).max(if x == a.floor() { i } else { 0 }); let n = peaks.len(); if *reverse { &peaks[n - 1 - i..=n - 1 - from] } else { &peaks[from..=i] } }.iter().fold((0f32, 0f32), |m, v| (m.0.min(v.0), m.1.max(v.1)));
                last = i;
                let fade = if *fade_in > 0.0 { (beat / fade_in).min(1.0) } else { 1.0 } * if *fade_out > 0.0 { ((c.length - beat) / fade_out).clamp(0.0, 1.0) } else { 1.0 };
                let n = mesh.vertices.len() as u32;
                mesh.colored_vertex(pos2(x, mid - (hi * half * fade as f32).max(0.5)), ink);
                mesh.colored_vertex(pos2(x, mid - (lo * half * fade as f32).min(-0.5)), mix(ink, color, 0.3));
                if n > 0 { mesh.add_triangle(n - 2, n - 1, n); mesh.add_triangle(n - 1, n + 1, n); }
                x += 1.0;
            }
            q.add(Shape::mesh(mesh));
        }
    }
}

pub fn open_clip(app: &mut App, s: &Shown, id: Id) {
    let Ok(c) = s.p.clip(id) else { return };
    app.choose(s, c.track);
    let v = app.view(s);
    v.clips = [id].into();
    match c.pattern() {
        Some(q) => (v.pattern, v.tab, v.roll.fitted) = (Some(q), Some(Tab::Roll), false),
        None => (v.piece, v.tab) = (Some(id), Some(Tab::Sound)),
    }
}

pub fn new_pattern(app: &mut App, s: &Shown, track: Id, start: f64) {
    let made = app.edit(s, "Add a part", |p| {
        let name = p.free_name(&p.track(track)?.name.clone());
        let length = p.beats_per_bar as f64 * 4.0;
        let id = p.add_pattern(&name, length);
        Ok((id, p.add_clip(track, start, length, Content::Pattern { pattern: id })?))
    });
    if let Some((pattern, clip)) = made {
        app.choose(s, track);
        let v = app.view(s);
        (v.pattern, v.clips, v.tab, v.roll.fitted) = (Some(pattern), [clip].into(), Some(Tab::Roll), false);
    }
}

/// Asks for a sound file and places it on a track, or on a new one.
pub fn ask_recording(app: &mut App, track: Id, start: f64) {
    app.work("Choosing", || FileDialog::new().add_filter("Sound", &kanade_studio::mapping::ENDINGS).pick_file().ok_or(kanade_core::Error(String::new())), move |app, f| if let Some(s) = app.shown() {
        let row = s.p.rows().position(|t| t.id == track).unwrap_or(usize::MAX);
        place_recording(app, &s, f, start, row)
    });
}

/// Places a sound file. When the row plays notes or there is none, it gets a new track, below that row.
pub fn place_recording(app: &mut App, s: &Shown, path: PathBuf, start: f64, row: usize) {
    let song = s.song.clone();
    app.work("Loading", move || {
        let seconds = Sample::read(&path)?.seconds();
        song.lock().edit(kanade_core::Author::User, "Place a recording", |p| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let there = p.rows().nth(row).map(|t| (t.id, t.source == Source::Recordings));
            let track = match there {
                Some((t, true)) => t,
                _ => {
                    let t = p.add_track(&name, Source::Recordings);
                    if there.is_some() { p.move_track(t, row + 1)? }
                    t
                }
            };
            let clock = p.clock();
            let length = clock.beat(clock.seconds(start) + seconds) - start;
            p.add_clip(track, start, length, Content::Audio { path, seconds, gain_db: 0.0, fade_in: 0.0, fade_out: 0.0, semitones: 0.0, reverse: false, effects: vec![] })
        })
    }, |app, clip| if let Some(s) = app.shown() && let Ok(c) = s.p.clip(clip) {
        app.choose(&s, c.track);
        let v = app.view(&s);
        (v.clips, v.piece, v.tab) = ([clip].into(), Some(clip), Some(Tab::Sound));
    });
}

fn menu(app: &mut App, ui: &mut Ui, s: &Shown, clip: Option<Id>, beat: f64, track: Option<Id>, near: f64) {
    let bar = s.p.beats_per_bar as f64;
    let Some(id) = clip.filter(|c| s.p.clip(*c).is_ok()) else {
        let Some(k) = track.and_then(|t| s.p.track(t).ok()) else { ui.label("Drop sounds here to add a track"); return };
        let track = k.id;
        let start = (beat / bar).floor() * bar;
        if k.instrument().is_some() {
            if ui.button("New part here").clicked() { new_pattern(app, s, track, start); ui.close(); }
            ui.menu_button("Repeat a part here", |ui| ScrollArea::vertical().max_height(320.0).show(ui, |ui| for q in &s.p.patterns {
                if ui.button(&q.name).clicked() {
                    app.edit(s, "Place a part", |p| p.add_clip(track, start, q.length, Content::Pattern { pattern: q.id }));
                    ui.close();
                }
            }));
        } else if ui.button("Place a sound file...").clicked() { ask_recording(app, track, start); ui.close(); }
        if ui.button("Comment here...").clicked() {
            comments::start(app, s, Spot { tracks: vec![track], pattern: None, from: start, to: start + bar, keys: None });
            ui.close();
        }
        return;
    };
    let Ok(c) = s.p.clip(id) else { return };
    let ids = app.view(s).clips.clone();
    match &c.content {
        Content::Pattern { pattern } => {
            let pattern = *pattern;
            if ui.button("Open in the piano roll").clicked() { open_clip(app, s, id); ui.close(); }
            if ui.button("Rename part...").clicked() { app.dialogs.rename = Some(Rename::Pattern(pattern, s.p.pattern(pattern).map_or(String::new(), |q| q.name.clone()))); ui.close(); }
            if ui.button("Give this clip its own copy").on_hover_text("Changes to it then leave the other places alone").clicked() {
                app.edit(s, "Copy a pattern", |p| {
                    let mut q = (**p.pattern(pattern)?).clone();
                    q.id = p.new_id();
                    q.name = p.free_name(&q.name);
                    p.clip_mut(id)?.content = Content::Pattern { pattern: q.id };
                    p.patterns.push(q.into());
                    Ok(())
                });
                ui.close();
            }
        }
        Content::Audio { reverse, .. } => {
            if ui.button("Change its sound and effects").clicked() { open_clip(app, s, id); ui.close(); }
            if ui.button(if *reverse { "Play it forwards" } else { "Play it backwards" }).clicked() { turn(app, s, &ids.iter().copied().collect::<Vec<_>>()); ui.close(); }
            if ui.button("Loudest moment on the beat").on_hover_text("Moves it a little, so that its strongest moment falls on the nearest beat").clicked() { strike(app, s, &ids.iter().copied().collect::<Vec<_>>()); ui.close(); }
            ui.menu_button("Write down its notes", |ui| for (name, about, one) in [("One voice", "A voice, a flute, a hummed tune: one note at a time", true), ("Several notes at once", "A piano, a guitar, a small group", false)] {
                if ui.button(name).on_hover_text(about).clicked() { write_down(app, s, id, one); ui.close(); }
            });
        }
    }
    if c.start < near && c.end() > near && ui.add(Button::new("Cut here").shortcut_text("C")).on_hover_text("Or point at the place and press C").clicked() { cut(app, s, &[id], near); ui.close(); }
    if ui.button("Comment...").on_hover_text("On the chosen clips").clicked() {
        let list: Vec<&Clip> = s.p.clips.iter().filter(|c| ids.contains(&c.id)).collect();
        let mut tracks: Vec<Id> = list.iter().map(|c| c.track).collect();
        tracks.sort();
        tracks.dedup();
        comments::start(app, s, Spot { tracks, pattern: None, from: list.iter().map(|c| c.start).fold(f64::INFINITY, f64::min), to: list.iter().map(|c| c.end()).fold(0.0, f64::max), keys: None });
        ui.close();
    }
    if ui.button("Try alternatives here").on_hover_text("Keeps what is here and gives you a copy to change. You can switch between them, and keep one").clicked() {
        let list: Vec<&Clip> = s.p.clips.iter().filter(|c| ids.contains(&c.id)).collect();
        let mut tracks: Vec<Id> = list.iter().map(|c| c.track).collect();
        tracks.sort();
        tracks.dedup();
        crate::versions::begin(app, s, tracks, list.iter().map(|c| c.start).fold(f64::INFINITY, f64::min), list.iter().map(|c| c.end()).fold(0.0, f64::max));
        ui.close();
    }
    ui.separator();
    if ui.add(Button::new("Repeat after").shortcut_text("Ctrl+D")).clicked() { duplicate(app, s); ui.close(); }
    if ui.add(Button::new(if c.mute { "Unmute" } else { "Mute" }).shortcut_text("M")).clicked() {
        let on = !c.mute;
        app.edit(s, "Mute clips", |p| { p.clips.iter_mut().filter(|c| ids.contains(&c.id)).for_each(|c| c.mute = on); Ok(()) });
        ui.close();
    }
    if ui.add(Button::new("Remove").shortcut_text("Del")).clicked() {
        app.edit(s, "Remove clips", |p| { p.remove_clips(&ids.iter().copied().collect::<Vec<_>>()); Ok(()) });
        ui.close();
    }
}
