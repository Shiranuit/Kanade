//! The song from left to right: tracks, clips, markers and the playhead.

use std::path::PathBuf;

use eframe::egui::{self, *};
use kanade_core::{Clip, Color, Content, Id, Marker, Note, PALETTE, Project, midi};
use kanade_engine::Sample;

use crate::files::FileDialog;
use crate::app::{App, Gift, Focus, Shown, Tab};
use crate::dialogs::Rename;
use crate::look::*;
use crate::{mixer, sound};

const HEAD: f32 = 168.0;
const RULER: f32 = 50.0;

#[derive(Default)]
pub enum Drag {
    #[default]
    None,
    Move { clips: Vec<(Id, f64, usize)>, from: Pos2, last: (f64, i64) },
    Trim { clips: Vec<(Id, f64)>, from: Pos2, last: f64 },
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
    let (del, all, copy, mute) = app.ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, egui::Key::Delete) || i.consume_key(Modifiers::NONE, egui::Key::Backspace), i.consume_key(Modifiers::COMMAND, egui::Key::A), i.consume_key(Modifiers::COMMAND, egui::Key::D), i.consume_key(Modifiers::NONE, egui::Key::M)));
    let chosen = app.view(s).clips.clone();
    if all {
        app.view(s).clips = s.p.clips.iter().map(|c| c.id).collect();
    }
    if chosen.is_empty() {
        return;
    }
    if del {
        app.edit(s, "Remove clips", |p| { p.clips.retain(|c| !chosen.contains(&c.id)); Ok(()) });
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

fn copy_clips(p: &mut Project, ids: &[Id], by: f64) -> kanade_core::Result<Vec<Id>> {
    ids.iter().map(|i| {
        let mut c = p.clip(*i)?.clone();
        c.id = p.new_id();
        c.start += by;
        let id = c.id;
        p.clips.push(c);
        Ok(id)
    }).collect()
}

fn clip_color(p: &Project, c: &Clip) -> Color {
    p.track(c.track).map_or(PALETTE[0], |t| t.color)
}

pub fn show(app: &mut App, ui: &mut Ui, rect: Rect, s: &Shown) {
    let t = th();
    let bar = s.p.beats_per_bar as f64;
    let ruler = Rect::from_min_max(rect.min + vec2(HEAD, 0.0), pos2(rect.right(), rect.top() + RULER));
    let lanes = Rect::from_min_max(pos2(ruler.left(), ruler.bottom()), rect.max);
    let heads = Rect::from_min_max(pos2(rect.left(), ruler.bottom()), pos2(ruler.left(), rect.bottom()));
    let all = s.p.tracks.len() as f32;

    let end = s.p.end().max(bar * 16.0);
    let v = app.view(s);
    if !v.fitted {
        v.fitted = true;
        v.scale = (lanes.width() / (end + bar) as f32).clamp(1.2, 40.0);
        v.row = ((lanes.height() - 34.0) / all.max(1.0)).clamp(38.0, 69.0);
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
        let i = s.p.tracks.iter().position(|t| t.id == c.track).unwrap_or(0);
        Rect::from_min_max(pos2(x_of(c.start) + 0.5, y_of(i) + 3.0), pos2(x_of(c.end()) - 0.5, y_of(i) + row - 5.0))
    };

    let p = ui.painter().with_clip_rect(lanes);
    for i in 0..s.p.tracks.len() {
        let y = y_of(i);
        p.rect_filled(Rect::from_min_max(pos2(lanes.left(), y), pos2(lanes.right(), y + row - 1.0)), 0.0, lift(t.bg, if i % 2 == 0 { 2 } else { 4 }));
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
    lines(&p, Rect::from_min_size(pos2(lanes.left(), -100.0), vec2(1.0, 1.0)), Rect::from_min_max(lanes.min, pos2(lanes.right(), (y_of(s.p.tracks.len())).min(lanes.bottom()))), left, scale, bar);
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
    for m in &s.p.markers {
        let x = x_of(m.beat);
        rp.vline(x, ruler.top() + 2.0..=ruler.bottom(), Stroke::new(1.5, t.accent));
        label(&rp, &m.name, pos2(x + 6.0, ruler.top() + 10.0), Align2::LEFT_CENTER, 11.0, true, t.accent, 200.0);
    }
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
        let near = s.p.markers.iter().position(|m| ((m.beat - beat) * scale as f64).abs() < 60.0 && beat >= m.beat - 0.1);
        if ui.button("Add a marker here").clicked() {
            let at = (beat / bar).round() * bar;
            app.edit(s, "Add a marker", |p| { p.markers.push(Marker { beat: at, name: "Part".into() }); p.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat)); Ok(()) });
            app.dialogs.rename = Some(Rename::Marker(at, "Part".into()));
            ui.close();
        }
        if let Some(i) = near {
            let name = s.p.markers[i].name.clone();
            if ui.button(format!("Rename \"{name}\"")).clicked() { app.dialogs.rename = Some(Rename::Marker(s.p.markers[i].beat, name.clone())); ui.close(); }
            if ui.button(format!("Remove \"{name}\"")).clicked() { app.edit(s, "Remove a marker", |p| { p.markers.remove(i); Ok(()) }); ui.close(); }
        }
        if s.p.loop_range.is_some() && ui.button("Clear the loop").clicked() { app.edit(s, "Clear the loop", |p| { p.loop_range = None; Ok(()) }); ui.close(); }
    });
    r.on_hover_text_at_pointer("Click to move the playhead. Shift+drag sets the loop. Right-click for markers");

    // --- clips
    let chosen = app.view(s).clips.clone();
    let mut hits: Vec<(Rect, &Clip)> = vec![];
    let single = s.p.tracks.iter().any(|t| t.solo);
    for c in &s.p.clips {
        let r = place(c);
        if !r.intersects(lanes) { continue; }
        hits.push((r, c));
        let track = s.p.track(c.track).ok();
        let silent = c.mute || track.is_some_and(|t| t.mute || (single && !t.solo));
        draw_clip(app, &p, s, c, r, silent, chosen.contains(&c.id), scale);
    }

    let r = ui.interact(lanes, ui.scope_id().with("lanes"), Sense::click_and_drag());
    let hit = |at: Pos2| hits.iter().rev().find(|h| h.0.contains(at)).map(|(r, c)| (c.id, at.x > r.right() - 7.0_f32.min(r.width() / 3.0)));
    if let Some(at) = r.hover_pos()
        && hit(at).is_some_and(|h| h.1) && matches!(app.timeline_drag, Drag::None) { ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal) }
    if matches!(app.timeline_drag, Drag::Trim { .. }) { ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal) }
    let (keep, copying) = ui.input(|i| (i.modifiers.shift || i.modifiers.command, i.modifiers.command));
    if r.clicked() || r.drag_started() || r.secondary_clicked() { app.focus = Focus::Timeline }
    if r.drag_started_by(PointerButton::Primary) {
        let from = ui.input(|i| i.pointer.press_origin()).unwrap_or(lanes.min);
        match hit(from) {
            Some((id, edge)) => {
                if !chosen.contains(&id) {
                    let v = app.view(s);
                    if !keep { v.clips.clear() }
                    v.clips.insert(id);
                }
                let mut ids: Vec<Id> = app.view(s).clips.iter().copied().collect();
                if edge {
                    app.timeline_drag = Drag::Trim { clips: ids.iter().filter_map(|i| Some((*i, s.p.clip(*i).ok()?.length))).collect(), from, last: 0.0 };
                } else {
                    if copying
                        && let Some(new) = app.drag(s, "clips", "Copy clips", |p| copy_clips(p, &ids, 0.0)) {
                            ids = new;
                            app.view(s).clips = ids.iter().copied().collect();
                        }
                    let p = s.song.project();
                    let clips = ids.iter().filter_map(|i| { let c = p.clip(*i).ok()?; Some((*i, c.start, p.tracks.iter().position(|t| t.id == c.track)?)) }).collect();
                    app.timeline_drag = Drag::Move { clips, from, last: (0.0, 0) };
                }
            }
            None => app.timeline_drag = Drag::Frame { from },
        }
    }
    if let (true, Some(at)) = (r.dragged_by(PointerButton::Primary), r.interact_pointer_pos()) {
        match std::mem::take(&mut app.timeline_drag) {
            Drag::Move { clips, from, last } => {
                let first = clips.iter().map(|c| c.1).fold(f64::INFINITY, f64::min);
                // The first clip lands on the grid, the others keep their distance.
                let by = snap(ui, first + ((at.x - from.x) / scale) as f64, scale, bar).max(0.0) - first;
                let (lowest, highest) = clips.iter().fold((usize::MAX, 0), |m, c| (m.0.min(c.2), m.1.max(c.2)));
                let down = (row_at(at.y) - row_at(from.y)).clamp(-(lowest as i64), s.p.tracks.len() as i64 - 1 - highest as i64);
                if (by, down) != last {
                    app.drag(s, "clips", "Move clips", |p| {
                        for (id, start, track) in &clips {
                            let to = p.tracks[(*track as i64 + down) as usize].id;
                            if let Ok(c) = p.clip_mut(*id) { (c.start, c.track) = (start + by, to) }
                        }
                        Ok(())
                    });
                }
                app.timeline_drag = Drag::Move { clips, from, last: (by, down) };
            }
            Drag::Trim { clips, from, last } => {
                let head = clips.first().and_then(|c| s.p.clip(c.0).ok()).map_or(0.0, |c| c.start);
                let first = clips.first().map_or(1.0, |c| c.1);
                let by = snap(ui, head + first + ((at.x - from.x) / scale) as f64, scale, bar) - head - first;
                if by != last {
                    let least = grid(scale, bar).min(0.25);
                    app.drag(s, "clips", "Trim clips", |p| {
                        for (id, length) in &clips {
                            if let Ok(c) = p.clip_mut(*id) { c.length = (length + by).max(least) }
                        }
                        Ok(())
                    });
                }
                app.timeline_drag = Drag::Trim { clips, from, last: by };
            }
            Drag::Frame { from } => {
                let f = Rect::from_two_pos(from, at);
                p.rect(f, 3.0, alpha(t.accent, 26), Stroke::new(1.0, t.accent), StrokeKind::Inside);
                app.view(s).clips = hits.iter().filter(|h| h.0.intersects(f)).map(|h| h.1.id).chain(if keep { chosen.iter().copied().collect() } else { vec![] }).collect();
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
            None => {
                if let Some(track) = usize::try_from(row_at(at.y)).ok().and_then(|i| s.p.tracks.get(i)) {
                    let start = (beat_at(at.x) / bar).floor() * bar;
                    new_pattern(app, s, track.id, start);
                }
            }
        }
    } else if let (true, Some(at)) = (r.clicked(), here) {
        let v = app.view(s);
        match hit(at) {
            Some((id, _)) => {
                if !keep { v.clips.clear() }
                if !v.clips.insert(id) { v.clips.remove(&id); }
                if let Ok(Content::Pattern { pattern }) = s.p.clip(id).map(|c| &c.content) { v.pattern = Some(*pattern) }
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
    }
    r.context_menu(|ui| {
        let (clip, beat, row) = ui.data(|d| d.get_temp::<(Option<Id>, f64, i64)>(spot)).unwrap_or((None, 0.0, 0));
        menu(app, ui, s, clip, beat, usize::try_from(row).ok().and_then(|i| s.p.tracks.get(i)).map(|t| t.id));
    });

    // --- things dropped from the browser, the instruments or other programs
    let row_of = |y: f32| row_at(y).clamp(0, s.p.tracks.len() as i64) as usize;
    if let Some(gift) = r.dnd_hover_payload::<Gift>()
        && let Some(at) = ui.input(|i| i.pointer.hover_pos()) {
            let i = row_of(at.y);
            let lane = Rect::from_min_size(pos2(lanes.left(), y_of(i)), vec2(lanes.width(), row - 1.0));
            p.rect_filled(lane, 0.0, alpha(t.accent, 18));
            let (from, length, text) = match &*gift {
                Gift::Sound(_) => (snap(ui, beat_at(at.x), scale, bar), 8.0 * bar as f32 / 4.0, "Place this sound here".to_string()),
                Gift::Effect(n, _) => (left, 0.0, s.p.tracks.get(i).map_or("Drop it on a track".into(), |k| format!("{n} changes the sound of {}", k.name))),
                g => match hit(at).and_then(|h| s.p.clip(h.0).ok()) {
                    Some(c) if matches!(c.content, Content::Pattern { .. }) => (c.start, c.length as f32, format!("Write notes for {} in this part", g.name())),
                    _ => ((beat_at(at.x) / bar).floor() * bar, bar as f32 * 4.0, format!("New part for {}", g.name())),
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
            Gift::Effect(name, kind) => match s.p.tracks.get(i).and_then(|k| strip_of(&s.p, k)) {
                Some(strip) => mixer::add_effect(app, s, strip, &name, kind),
                None => app.toast("This track has no sound yet. Give it an instrument first", true),
            },
            g => {
                let onto = hit(at).map(|h| h.0);
                sound::take(app, s, g, i, (start / bar).floor() * bar, onto);
            }
        }
    }
    if s.p.clips.is_empty() && !DragAndDrop::has_payload_of_type::<Gift>(ui.ctx()) {
        let c = pos2(lanes.center().x, y_of(s.p.tracks.len()).clamp(lanes.top(), lanes.bottom() - 90.0) + 50.0);
        label(&p, "Your song is empty", c, Align2::CENTER_CENTER, 16.0, true, t.dim, lanes.width());
        label(&p, "Drag an instrument from the left onto a track, or double-click a track to write notes", c + vec2(0.0, 24.0), Align2::CENTER_CENTER, 12.5, false, t.faint, lanes.width());
    }

    let x = x_of(s.status.beat);
    if x >= lanes.left() - 1.0 {
        playhead(&ui.painter().with_clip_rect(Rect::from_min_max(ruler.min - vec2(7.0, 0.0), lanes.max)), x, ruler.bottom() - 16.0, lanes.bottom());
    }
    draw_heads(app, ui, heads, rect, s, top, row);
}

fn draw_heads(app: &mut App, ui: &mut Ui, heads: Rect, rect: Rect, s: &Shown, top: f32, row: f32) {
    let t = th();
    ui.painter().rect_filled(Rect::from_min_max(rect.min, pos2(heads.right(), heads.top())), 0.0, t.panel);
    label(ui.painter(), "TRACKS", rect.min + vec2(16.0, RULER / 2.0), Align2::LEFT_CENTER, 10.5, true, t.faint, 100.0);
    let mut ui = ui.new_child(UiBuilder::new().max_rect(heads).id_salt("heads"));
    ui.set_clip_rect(heads);
    let p = ui.painter().clone();
    p.rect_filled(heads, 0.0, t.panel);
    for (i, k) in s.p.tracks.iter().enumerate() {
        let r = Rect::from_min_size(pos2(heads.left(), heads.top() + i as f32 * row - top), vec2(HEAD, row - 1.0));
        if !r.intersects(heads) { continue; }
        let c = col(k.color);
        let whole = ui.interact(r, ui.scope_id().with(("head", k.id)), Sense::click());
        p.rect_filled(r, 0.0, if whole.hovered() { lift(t.panel, 7) } else { lift(t.panel, 2) });
        p.rect_filled(Rect::from_min_size(r.min, vec2(4.0, r.height())), 0.0, c);
        let small = row < 46.0;
        let y = if small { r.center().y } else { r.top() + row * 0.29 };
        label(&p, &k.name, pos2(r.left() + 16.0, y), Align2::LEFT_CENTER, 13.0, true, if k.mute { t.faint } else { t.text }, if small { HEAD - 78.0 } else { HEAD - 26.0 });
        let base = if small { pos2(r.right() - 56.0, r.center().y - 9.0) } else { pos2(r.left() + 16.0, r.top() + row * 0.52) };
        if switch(&ui, Rect::from_min_size(base, vec2(22.0, 18.0)), ("m", k.id), "M", k.mute, t.accent).on_hover_text("Mute").clicked() {
            app.edit(s, "Mute a track", |p| { let x = p.track_mut(k.id)?; x.mute = !x.mute; Ok(()) });
        }
        if switch(&ui, Rect::from_min_size(base + vec2(26.0, 0.0), vec2(22.0, 18.0)), ("s", k.id), "S", k.solo, WARM).on_hover_text("Hear this track alone").clicked() {
            app.edit(s, "Solo a track", |p| { let x = p.track_mut(k.id)?; x.solo = !x.solo; Ok(()) });
        }
        if whole.double_clicked() { app.dialogs.rename = Some(Rename::Track(k.id, k.name.clone())) }
        whole.context_menu(|ui| {
            if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Track(k.id, k.name.clone())); ui.close(); }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 3.0;
                for x in PALETTE {
                    let (r, q) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                    flat(ui.painter(), r, 4.0, col(x));
                    if q.clicked() { app.edit(s, "Colour a track", |p| { p.track_mut(k.id)?.color = x; Ok(()) }); ui.close(); }
                }
            });
            if i > 0 && ui.button("Move up").clicked() { app.edit(s, "Move a track", |p| { p.tracks.swap(i, i - 1); Ok(()) }); ui.close(); }
            if i + 1 < s.p.tracks.len() && ui.button("Move down").clicked() { app.edit(s, "Move a track", |p| { p.tracks.swap(i, i + 1); Ok(()) }); ui.close(); }
            if ui.button("Remove").clicked() { app.edit(s, "Remove a track", |p| p.remove_track(k.id)); ui.close(); }
        });
    }
    let y = heads.top() + s.p.tracks.len() as f32 * row - top;
    if button(&ui, Rect::from_min_size(pos2(heads.left() + 10.0, y + 5.0), vec2(HEAD - 20.0, 24.0)), "add", "+ Track", Kind::Ghost, 12.0).clicked() {
        app.edit(s, "Add a track", |p| { let n = p.tracks.len() + 1; p.add_track(&format!("Track {n}")); Ok(()) });
    }
    p.vline(heads.right() - 0.5, heads.y_range(), Stroke::new(1.0, lift(t.bg, -8)));
}

fn draw_clip(app: &App, p: &Painter, s: &Shown, c: &Clip, r: Rect, silent: bool, chosen: bool, scale: f32) {
    let t = th();
    let mut color = col(clip_color(&s.p, c));
    if silent { color = mix(color, lift(t.line, 14), 0.78) }
    shadow(p, r, 6.0, 6, 2, 100);
    plate(p, r, 6.0, mix(color, t.bg, 0.58), mix(color, t.bg, 0.70), Some(if chosen { Color32::from_rgb(255, 238, 222) } else { mix(color, t.bg, 0.30) }));
    let title = if r.height() > 40.0 { 16.0 } else { 0.0 };
    let name = match &c.content {
        Content::Pattern { pattern } => s.p.pattern(*pattern).map_or(String::new(), |q| q.name.clone()),
        Content::Audio { path, .. } => path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
    };
    if title > 0.0 && r.width() > 8.0 {
        plate(p, Rect::from_min_size(r.min + Vec2::splat(1.0), vec2(r.width() - 2.0, title)), 5.0, mix(color, t.bg, 0.16), mix(color, t.bg, 0.24), None);
        if r.width() > 22.0 { label(p, name, r.min + vec2(7.0, 9.0), Align2::LEFT_CENTER, 11.0, true, Color32::from_rgb(20, 17, 17), r.width() - 12.0); }
    }
    let inside = Rect::from_min_max(r.min + vec2(1.0, title + 5.0), r.max - vec2(1.0, 5.0));
    let q = p.with_clip_rect(inside.intersect(p.clip_rect()));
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
        Content::Audio { path, seconds, gain_db, fade_in, fade_out, semitones, .. } => {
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
                let (lo, hi) = peaks[last.min(i).max(if x == a.floor() { i } else { 0 })..=i].iter().fold((0f32, 0f32), |m, v| (m.0.min(v.0), m.1.max(v.1)));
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

/// Where the sound of a playlist track goes: the mixer track of what was placed on it last.
fn strip_of(p: &Project, track: &kanade_core::Track) -> Option<Id> {
    p.clips.iter().rev().filter(|c| c.track == track.id).find_map(|c| match &c.content {
        Content::Audio { output, .. } => Some(*output),
        Content::Pattern { pattern } => p.pattern(*pattern).ok()?.notes.first().and_then(|n| p.channel(n.channel).ok()).map(|c| c.output),
    }).or_else(|| p.channels.iter().find(|c| c.name == track.name).map(|c| c.output))
}

pub fn open_clip(app: &mut App, s: &Shown, id: Id) {
    let Ok(c) = s.p.clip(id) else { return };
    if let Content::Pattern { pattern } = c.content {
        let channel = s.p.pattern(pattern).ok().and_then(|q| q.notes.first().map(|n| n.channel));
        let v = app.view(s);
        v.pattern = Some(pattern);
        v.channel = channel.or(v.channel);
        v.tab = Some(Tab::Roll);
        v.roll.fitted = false;
    }
}

pub fn new_pattern(app: &mut App, s: &Shown, track: Id, start: f64) {
    let made = app.edit(s, "Add a pattern", |p| {
        let name = p.track(track)?.name.clone();
        let same = p.patterns.iter().filter(|q| q.name.starts_with(&name)).count();
        let length = p.beats_per_bar as f64 * 4.0;
        let id = p.add_pattern(&if same == 0 { name } else { format!("{name} {}", same + 1) }, length);
        Ok((id, p.add_clip(track, start, length, Content::Pattern { pattern: id })?))
    });
    if let Some((pattern, clip)) = made {
        // A track goes on with the instrument it has.
        let channel = s.p.track(track).ok().and_then(|k| strip_of(&s.p, k)).and_then(|m| s.p.channels.iter().find(|c| c.output == m)).map(|c| c.id);
        let v = app.view(s);
        v.channel = channel.or(v.channel);
        v.pattern = Some(pattern);
        v.clips = [clip].into();
        v.tab = Some(Tab::Roll);
        v.roll.fitted = false;
    }
}

/// Puts a sound file on the playlist, on a new track when `row` lies below the last one.
pub fn place_recording(app: &mut App, s: &Shown, path: PathBuf, start: f64, row: usize) {
    let song = s.song.clone();
    app.work("Loading", move || {
        let seconds = Sample::read(&path)?.seconds();
        song.lock().edit(kanade_core::Author::User, "Place a recording", |p| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let track = match p.tracks.get(row) { Some(t) => t.id, None => p.add_track(&name) };
            let name = p.track(track)?.name.clone();
            let output = match p.mixer.iter().find(|m| m.name == name) { Some(m) => m.id, None => p.add_mixer_track(&name) };
            let clock = p.clock();
            let length = clock.beat(clock.seconds(start) + seconds) - start;
            p.add_clip(track, start, length, Content::Audio { path, seconds, gain_db: 0.0, fade_in: 0.0, fade_out: 0.0, output, semitones: 0.0 })
        })
    }, |_, _| ());
}

fn menu(app: &mut App, ui: &mut Ui, s: &Shown, clip: Option<Id>, beat: f64, track: Option<Id>) {
    let bar = s.p.beats_per_bar as f64;
    let Some(id) = clip.filter(|c| s.p.clip(*c).is_ok()) else {
        let Some(track) = track else { ui.label("Drop sounds here to add a track"); return };
        let start = (beat / bar).floor() * bar;
        if ui.button("New pattern here").clicked() { new_pattern(app, s, track, start); ui.close(); }
        ui.menu_button("Place a pattern", |ui| ScrollArea::vertical().max_height(320.0).show(ui, |ui| for q in &s.p.patterns {
            if ui.button(&q.name).clicked() {
                app.edit(s, "Place a pattern", |p| p.add_clip(track, start, q.length, Content::Pattern { pattern: q.id }));
                ui.close();
            }
        }));
        if ui.button("Place a recording...").clicked() {
            let row = s.p.tracks.iter().position(|t| t.id == track).unwrap_or(0);
            app.work("Choosing", move || FileDialog::new().add_filter("Sound", &kanade_studio::mapping::ENDINGS).pick_file().ok_or(kanade_core::Error(String::new())), move |app, f| if let Some(s) = app.shown() { place_recording(app, &s, f, start, row) });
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
            if ui.button("Rename pattern...").clicked() { app.dialogs.rename = Some(Rename::Pattern(pattern, s.p.pattern(pattern).map_or(String::new(), |q| q.name.clone()))); ui.close(); }
            if ui.button("Give this clip its own copy").on_hover_text("Changes to it then leave the other places alone").clicked() {
                app.edit(s, "Copy a pattern", |p| {
                    let mut q = (**p.pattern(pattern)?).clone();
                    q.id = p.new_id();
                    q.name += " b";
                    p.clip_mut(id)?.content = Content::Pattern { pattern: q.id };
                    p.patterns.push(q.into());
                    Ok(())
                });
                ui.close();
            }
        }
        Content::Audio { gain_db, fade_in, fade_out, semitones, .. } => {
            let (mut g, mut a, mut b, mut k) = (*gain_db, *fade_in, *fade_out, *semitones);
            let mut changed = false;
            Grid::new("audio").num_columns(2).show(ui, |ui| {
                ui.label("Level"); changed |= ui.add(Slider::new(&mut g, -36.0..=12.0).suffix(" dB")).changed(); ui.end_row();
                ui.label("Fade in"); changed |= ui.add(Slider::new(&mut a, 0.0..=c.length).suffix(" beats")).changed(); ui.end_row();
                ui.label("Fade out"); changed |= ui.add(Slider::new(&mut b, 0.0..=c.length).suffix(" beats")).changed(); ui.end_row();
                ui.label("Pitch"); changed |= ui.add(Slider::new(&mut k, -24.0..=24.0).step_by(1.0).suffix(" semitones")).changed(); ui.end_row();
            });
            if changed {
                app.drag(s, "audio", "Change a recording", |p| {
                    if let Content::Audio { gain_db, fade_in, fade_out, semitones, .. } = &mut p.clip_mut(id)?.content { (*gain_db, *fade_in, *fade_out, *semitones) = (g, a, b, k) }
                    Ok(())
                });
            }
        }
    }
    ui.separator();
    if ui.add(Button::new("Repeat after").shortcut_text("Ctrl+D")).clicked() { duplicate(app, s); ui.close(); }
    if ui.add(Button::new(if c.mute { "Unmute" } else { "Mute" }).shortcut_text("M")).clicked() {
        let on = !c.mute;
        app.edit(s, "Mute clips", |p| { p.clips.iter_mut().filter(|c| ids.contains(&c.id)).for_each(|c| c.mute = on); Ok(()) });
        ui.close();
    }
    if ui.add(Button::new("Remove").shortcut_text("Del")).clicked() {
        app.edit(s, "Remove clips", |p| { p.clips.retain(|c| !ids.contains(&c.id)); Ok(()) });
        ui.close();
    }
}
