//! How loud and how near the tracks stand beside each other, and how the song moves from section to section.

use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{Id, SongId};
use kanade_studio::cover::Covered;
use kanade_studio::mix::{Place, Scenery, far_of, hall, remarks, set_far, thirds};

use crate::app::{App, Shown};
use crate::look::*;

/// The softest that is drawn, in dB below the loudest track.
const SOFT: f64 = 40.0;

#[derive(Default)]
pub struct Weigh {
    open: bool,
    busy: bool,
    /// What was measured, with where the faders stood then.
    found: Option<(SongId, Vec<(Place, f32)>)>,
    /// Which track hides which, and at which state of the song that was.
    covered: Option<(SongId, u64, Vec<Covered>)>,
}

#[derive(Default)]
pub struct Scenes {
    open: bool,
    busy: bool,
    found: Option<(SongId, u64, Arc<Vec<Scenery>>)>,
}

pub fn balance(app: &mut App, s: &Shown) {
    app.weigh.open = true;
    if app.weigh.busy { return }
    app.weigh.busy = true;
    let (studio, id) = (app.studio.clone(), s.id);
    let faders: Vec<(Id, f32)> = s.p.tracks.iter().map(|t| (t.id, t.gain_db)).collect();
    app.work("Measuring the tracks", move || Ok(studio.places(id, None)), move |app, r| {
        app.weigh.busy = false;
        match r {
            Ok(l) => app.weigh.found = Some((id, l.into_iter().map(|x| { let g = faders.iter().find(|f| f.0 == x.track).map_or(0.0, |f| f.1); (x, g) }).collect())),
            Err(e) => { app.weigh.open = app.weigh.found.is_some(); app.toast(e.0, true) }
        }
    });
}

pub fn cover(app: &mut App, s: &Shown) {
    if app.weigh.busy { return }
    app.weigh.busy = true;
    let (studio, id, revision) = (app.studio.clone(), s.id, s.song.lock().revision());
    app.work("Looking for hidden tracks", move || Ok(studio.covered(id, None)), move |app, r| {
        app.weigh.busy = false;
        match r {
            Ok(l) => app.weigh.covered = Some((id, revision, l)),
            Err(e) => app.toast(e.0, true),
        }
    });
}

/// A row for each track: how much of it is hidden, by whom and where.
fn covered(app: &App, ui: &mut Ui, s: &Shown) {
    let t = th();
    let Some((_, revision, list)) = app.weigh.covered.as_ref().filter(|c| c.0 == s.id) else { return };
    ui.separator();
    ui.add(Label::new(RichText::new("How much of each track disappears under the others. What accompanies may be hidden in part; what tells the melody should not.").color(t.dim)).wrap());
    if *revision != s.song.lock().revision() { ui.label(RichText::new("The song has changed since").color(t.faint).size(11.5)); }
    ScrollArea::vertical().id_salt("covered").max_height(200.0).show(ui, |ui| for c in list {
        let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let (y, p) = (r.center().y, ui.painter());
        let color = s.p.track(c.track).map_or(t.accent, |k| col(k.color));
        dot(p, pos2(r.left() + 8.0, y), 4.0, color);
        label(p, &c.name, pos2(r.left() + 20.0, y), Align2::LEFT_CENTER, 12.5, false, t.text, 138.0);
        let bar = Rect::from_x_y_ranges(r.left() + 168.0..=r.left() + 268.0, y - 3.0..=y + 3.0);
        p.rect_filled(bar, 2.0, t.line);
        p.rect_filled(Rect::from_min_max(bar.min, pos2(bar.left() + bar.width() * c.hidden.clamp(0.0, 1.0), bar.bottom())), 2.0, color);
        label(p, format!("{:.0} %", c.hidden * 100.0), pos2(r.left() + 280.0, y), Align2::LEFT_CENTER, 11.5, false, t.dim, 44.0);
        if c.hidden < 0.05 { continue }
        let by = c.by.iter().take(2).map(|b| b.1.as_str()).collect::<Vec<_>>().join(" and ");
        label(p, format!("by {by}"), pos2(r.left() + 330.0, y), Align2::LEFT_CENTER, 11.5, false, t.dim, 270.0);
        q.on_hover_text(format!("Mostly between {:.0} and {:.0} Hz, worst from beat {:.0} to {:.0} ({:.0} %).\nAnother octave, fewer notes at the same moments, a lower level or an equalizer cut there in what hides it would help.", c.region.0, c.region.1, c.worst.0, c.worst.1, c.worst.2 * 100.0));
    });
}

pub fn scenes(app: &mut App, s: &Shown) {
    app.scenes.open = true;
    if app.scenes.busy { return }
    app.scenes.busy = true;
    let (studio, id, revision) = (app.studio.clone(), s.id, s.song.lock().revision());
    app.work("Measuring the sections", move || Ok(studio.scenery(id)), move |app, r| {
        app.scenes.busy = false;
        match r {
            Ok(l) => app.scenes.found = Some((id, revision, Arc::new(l))),
            Err(e) => { app.scenes.open = app.scenes.found.is_some(); app.toast(e.0, true) }
        }
    });
}

pub fn windows(app: &mut App, ctx: &Context, s: &Shown) {
    if app.weigh.open {
        let mut open = true;
        Window::new("Balance").open(&mut open).default_pos(ctx.content_rect().center() - vec2(310.0, 290.0)).resizable(false).collapsible(false).show(ctx, |ui| { ui.set_width(620.0); tracks(app, ui, s) });
        app.weigh.open &= open;
    }
    if app.scenes.open {
        let mut open = true;
        Window::new("Section by section").open(&mut open).default_pos(ctx.content_rect().center() - vec2(340.0, 220.0)).resizable(false).collapsible(false).show(ctx, |ui| { ui.set_width(680.0); sections(app, ui, s) });
        app.scenes.open &= open;
    }
}

/// A track to pull along. `v` lies between 0 and 1. Returns where it is pulled to.
fn slide(ui: &mut Ui, r: Rect, id: (&str, Id), v: f32, color: Color32) -> Option<f32> {
    let t = th();
    let x = ui.interact(r.expand2(vec2(6.0, 9.0)), ui.scope_id().with(id), Sense::click_and_drag());
    let at = r.left() + v.clamp(0.0, 1.0) * r.width();
    let p = ui.painter();
    p.rect_filled(r, 2.0, t.line);
    p.rect_filled(Rect::from_min_max(r.min, pos2(at, r.bottom())), 2.0, mix(color, t.panel, 0.35));
    dot(p, pos2(at, r.center().y), if x.hovered() || x.dragged() { 6.5 } else { 5.5 }, color);
    x.interact_pointer_pos().filter(|_| x.dragged() || x.is_pointer_button_down_on()).map(|p| ((p.x - r.left()) / r.width()).clamp(0.0, 1.0))
}

fn tracks(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    ui.add(Label::new(RichText::new("Kanade has listened to each track on its own. Pull a track to where you want it among the others: its fader and its echo follow, and you hear it at once while the song plays.").color(t.dim)).wrap());
    ui.horizontal(|ui| {
        if ui.add_enabled(!app.weigh.busy, Button::new("Measure again")).on_hover_text("After changes to notes, sounds or effects").clicked() { balance(app, s) }
        if ui.add_enabled(!app.weigh.busy, Button::new("What hides what?")).on_hover_text("Finds tracks that disappear under others, and where").clicked() { cover(app, s) }
        if app.weigh.busy { ui.spinner(); }
    });
    let Some((_, found)) = app.weigh.found.as_ref().filter(|f| f.0 == s.id) else { return };
    let hall = hall(&s.p);
    // As loud as it is with the fader where it stands now.
    let list: Vec<(Id, String, Color32, f32, Option<f64>, f32)> = found.iter().filter_map(|(x, then)| {
        let k = s.p.track(x.track).ok()?;
        Some((k.id, k.name.clone(), col(k.color), k.gain_db, x.loudness.map(|l| l + (k.gain_db - then) as f64), far_of(k.sends.iter().find(|x| Some(x.to) == hall).map(|x| x.gain_db))))
    }).collect();
    // Measured by the loudest when it was measured, so that the others stand still while one is pulled.
    let top = found.iter().filter_map(|x| x.0.loudness).fold(f64::NEG_INFINITY, f64::max);
    ui.separator();
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    for (x, w) in [(166.0, "SOFT"), (330.0, "LOUD"), (440.0, "NEAR"), (560.0, "FAR")] { label(ui.painter(), w, pos2(head.left() + x, head.center().y), Align2::LEFT_CENTER, 10.0, false, t.faint, 60.0); }
    ScrollArea::vertical().max_height(420.0).show(ui, |ui| for (id, name, color, fader, loud, far) in list {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
        let y = r.center().y;
        dot(ui.painter(), pos2(r.left() + 8.0, y), 4.0, color);
        label(ui.painter(), &name, pos2(r.left() + 20.0, y), Align2::LEFT_CENTER, 12.5, false, t.text, 138.0);
        let bar = |a: f32, b: f32| Rect::from_x_y_ranges(r.left() + a..=r.left() + b, y - 2.0..=y + 2.0);
        match loud {
            Some(l) => {
                let v = 1.0 + (l - top) / SOFT;
                if let Some(to) = slide(ui, bar(168.0, 358.0), ("loud", id), v as f32, color) {
                    let db = (fader + ((to as f64 - v) * SOFT) as f32).clamp(-60.0, 24.0);
                    app.drag(s, &format!("gain {id}"), &format!("Set the level of {name}"), |p| p.set_level(id, db));
                }
                label(ui.painter(), if l >= top - 0.05 && l <= top + 0.05 { "0 dB".into() } else { format!("{:+.0} dB", l - top) }, pos2(r.left() + 372.0, y), Align2::LEFT_CENTER, 11.5, false, t.dim, 60.0);
            }
            None => { label(ui.painter(), "silent", pos2(r.left() + 168.0, y), Align2::LEFT_CENTER, 11.5, false, t.faint, 100.0); }
        }
        if let Some(to) = slide(ui, bar(442.0, 582.0), ("far", id), far, color) {
            app.drag(s, &format!("far {id}"), &format!("Set how far {name} is"), |p| set_far(p, id, to));
        }
    });
    ui.add_space(4.0);
    ui.label(RichText::new("What tells the melody is usually the loudest and nearest. What accompanies it lies 6 to 12 dB below, and what only colours the air further still.").size(11.5).color(t.faint));
    covered(app, ui, s);
}

fn sections(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    ui.add(Label::new(RichText::new("How the song moves from one section to the next. Sections that sound alike in everything tell nothing new.").color(t.dim)).wrap());
    ui.horizontal(|ui| {
        if ui.add_enabled(!app.scenes.busy, Button::new("Measure again")).clicked() { scenes(app, s) }
        if app.scenes.busy { ui.spinner(); }
    });
    let Some((_, revision, list)) = app.scenes.found.clone().filter(|f| f.0 == s.id) else { return };
    if revision != s.song.lock().revision() { ui.label(RichText::new("The song has changed since").color(t.faint).size(11.5)); }
    ui.separator();
    const PLACES: [(f32, &str); 7] = [(6.0, "SECTION"), (140.0, "LOUDNESS"), (352.0, "DEEP"), (412.0, "MIDDLE"), (482.0, "HIGH"), (542.0, "WIDTH"), (602.0, "TRACKS")];
    let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    for (x, w) in PLACES { label(ui.painter(), w, pos2(head.left() + x, head.center().y), Align2::LEFT_CENTER, 10.0, false, t.faint, 70.0); }
    let top = list.iter().filter_map(|x| x.sound.as_ref()).map(|m| m.loudness).fold(f64::NEG_INFINITY, f64::max);
    let mut before: Option<f64> = None;
    for x in list.iter() {
        let (r, hover) = ui.allocate_exact_size(vec2(ui.available_width(), 25.0), Sense::hover());
        if hover.hovered() { ui.painter().rect_filled(r, 5.0, t.raised); }
        let (p, y) = (ui.painter().clone(), r.center().y);
        let say = |i: usize, w: String| label(&p, w, pos2(r.left() + PLACES[i].0, y), Align2::LEFT_CENTER, 12.0, false, t.text, 64.0);
        label(&p, &x.name, pos2(r.left() + 6.0, y), Align2::LEFT_CENTER, 12.5, false, t.text, 126.0);
        let Some(m) = &x.sound else { say(1, "silent".into()); before = None; continue };
        let wide = ((1.0 - (top - m.loudness) / 30.0).clamp(0.02, 1.0) * 120.0) as f32;
        p.rect_filled(Rect::from_x_y_ranges(r.left() + 140.0..=r.left() + 140.0 + wide, y - 5.0..=y + 5.0), CornerRadius { nw: 0, sw: 0, ne: 4, se: 4 }, t.accent);
        label(&p, format!("{:.1}{}", m.loudness, before.map_or(String::new(), |b| format!("  {:+.1}", m.loudness - b))), pos2(r.left() + 268.0, y), Align2::LEFT_CENTER, 11.5, false, t.dim, 80.0);
        for (i, v) in thirds(m).into_iter().enumerate() { say(2 + i, if v > -0.5 { "0 dB".into() } else { format!("{v:.0} dB") }); }
        say(5, format!("{:.0} %", m.width * 100.0));
        say(6, x.playing.to_string());
        before = Some(m.loudness);
        hover.on_hover_text(format!("{:.0} s long. Between its quiet and loud moments lie {:.0} dB.\nLoudness is in LUFS, the change from the section before beside it.\nDeep, middle and high tell how far each lies below the whole.", m.seconds, m.range));
    }
    ui.add_space(4.0);
    for x in remarks(&list) { ui.add(Label::new(RichText::new(x).color(t.text)).wrap()); }
}
