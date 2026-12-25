//! The song beside another piece, in a window.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::*;
use kanade_core::SongId;
use kanade_studio::beside::{Measured, Row, rows};
use crate::files::FileDialog;

use crate::app::{App, Shown};
use crate::look::*;

/// Two colours that people with any kind of sight can tell apart on a dark ground.
const MINE: Color32 = Color32::from_rgb(217, 112, 58);
const THEIRS: Color32 = Color32::from_rgb(76, 147, 222);

#[derive(Default)]
pub struct Beside {
    pub open: bool,
    file: Option<PathBuf>,
    /// Only the looped part of the song.
    looped: bool,
    busy: bool,
    found: Option<Found>,
}

struct Found {
    song: SongId,
    revision: u64,
    file: PathBuf,
    mine: Measured,
    theirs: Measured,
    rows: Arc<Vec<Row>>,
}

pub fn window(app: &mut App, ctx: &Context, s: &Shown) {
    if !app.beside.open { return }
    let mut open = true;
    Window::new("Beside another piece").open(&mut open).default_width(620.0).default_pos(ctx.content_rect().center() - vec2(310.0, 290.0)).resizable(false).collapsible(false).show(ctx, |ui| content(app, ui, s));
    app.beside.open = open;
}

pub fn compare(app: &mut App, s: &Shown, file: PathBuf) {
    app.beside.file = Some(file.clone());
    if app.beside.busy { return }
    app.beside.busy = true;
    let (studio, id, revision) = (app.studio.clone(), s.id, s.song.lock().revision());
    let range = s.p.loop_range.filter(|_| app.beside.looped);
    let path = file.clone();
    app.work("Comparing", move || Ok(studio.beside(id, range, |_| (), &path, None).map(|b| (b.mine, b.theirs))), move |app, r| {
        app.beside.busy = false;
        match r {
            Ok((mine, theirs)) => app.beside.found = Some(Found { song: id, revision, file, mine, theirs, rows: Arc::new(rows(&mine, &theirs)) }),
            Err(e) => app.toast(e.0, true),
        }
    });
}

fn content(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    ui.add(Label::new(RichText::new("Choose a piece that sounds the way you want yours to sound. Kanade measures both and shows where they differ. Nothing is copied from it.").color(t.dim)).wrap());
    ui.horizontal(|ui| {
        if ui.add_enabled(!app.beside.busy, Button::new(if app.beside.file.is_some() { "Another file..." } else { "Choose a file..." })).clicked() {
            app.work("Choosing", || FileDialog::new().add_filter("Sound", &["wav", "flac", "mp3", "ogg", "m4a", "aac", "aiff", "aif"]).pick_file().ok_or(kanade_core::Error(String::new())), |app, f| {
                app.beside.file = Some(f.clone());
                app.beside.found = None;
                if let Some(s) = app.shown() { compare(app, &s, f) }
            });
        }
        let Some(f) = app.beside.file.clone() else { return };
        if ui.add_enabled(!app.beside.busy, Button::new("Compare again")).clicked() { compare(app, s, f.clone()) }
        if s.p.loop_range.is_some() { ui.checkbox(&mut app.beside.looped, "Only the looped part"); }
        if app.beside.busy { ui.spinner(); }
    });
    let Some(f) = app.beside.found.as_ref().filter(|f| f.song == s.id && Some(&f.file) == app.beside.file.as_ref()) else { return };
    let (list, mine, theirs, file) = (f.rows.clone(), f.mine, f.theirs, f.file.clone());
    if f.revision != s.song.lock().revision() { ui.label(RichText::new("The song has changed since").color(t.faint).size(11.5)); }
    ui.separator();
    ui.horizontal(|ui| {
        for (c, n) in [(MINE, s.p.name.clone()), (THEIRS, file.file_stem().unwrap_or_default().to_string_lossy().into_owned())] {
            let (r, _) = ui.allocate_exact_size(vec2(12.0, 14.0), Sense::hover());
            dot(ui.painter(), r.center(), 5.0, c);
            ui.add(Label::new(RichText::new(n).family(bold())).truncate());
            ui.add_space(10.0);
        }
        // As loud as the song, since louder always seems better. Never so loud that it distorts.
        let gain = (mine.loudness - theirs.loudness).min(-theirs.loudness - theirs.punch) as f32;
        if ui.button("Listen to it").on_hover_text("As loud as your song, so that you compare the sound and not the loudness. Click again to stop").clicked() { app.listen_at(file.clone(), gain) }
    });
    ui.add_space(4.0);
    for (tone, head) in [(false, "AS A WHOLE"), (true, "WHERE THE SOUND LIES, FROM LOW TO HIGH")] {
        ui.label(RichText::new(head).size(10.5).color(t.faint));
        for r in list.iter().filter(|r| r.tone == tone) { row(ui, r) }
        ui.add_space(6.0);
    }
    ui.label(RichText::new("These are measurements, not faults: another kind of piece may well differ.").size(11.5).color(t.faint));
}

/// Limits of the scale each thing is drawn on.
fn scale(r: &Row) -> (f64, f64) {
    match r.unit { "LUFS" => (-40.0, 0.0), "LU" => (0.0, 25.0), "%" => (0.0, 120.0), _ if r.tone => (-50.0, 0.0), _ => (0.0, 35.0) }
}

fn row(ui: &mut Ui, r: &Row) {
    let t = th();
    let (rect, hover) = ui.allocate_exact_size(vec2(ui.available_width(), 24.0), Sense::hover());
    let p = ui.painter_at(rect);
    if hover.hovered() { p.rect_filled(rect, 5.0, t.raised); }
    let y = rect.center().y;
    let mut name = r.name.to_owned();
    if let Some(c) = name.get_mut(..1) { c.make_ascii_uppercase() }
    label(&p, name, pos2(rect.left() + 6.0, y), Align2::LEFT_CENTER, 12.5, false, t.text, 100.0);
    let bar = Rect::from_x_y_ranges(rect.left() + 112.0..=rect.left() + 352.0, y - 1.0..=y + 1.0);
    p.rect_filled(bar, 1.0, t.line);
    let (low, high) = scale(r);
    let x = |v: f64| bar.left() + ((v - low) / (high - low)).clamp(0.0, 1.0) as f32 * bar.width();
    let (a, b) = (x(r.mine), x(r.theirs));
    p.line_segment([pos2(a, y), pos2(b, y)], Stroke::new(2.0, t.dim));
    for (x, c) in [(b, THEIRS), (a, MINE)] {
        p.circle_filled(pos2(x, y), 7.0, t.panel);
        p.circle_filled(pos2(x, y), 5.0, c);
    }
    let digits = if r.unit == "%" { 0 } else { 1 };
    label(&p, format!("{:.digits$} / {:.digits$} {}", r.mine, r.theirs, r.unit), pos2(rect.left() + 364.0, y), Align2::LEFT_CENTER, 11.5, false, t.dim, 116.0);
    if let Some(x) = &r.remark { label(&p, x.as_str(), pos2(rect.left() + 484.0, y), Align2::LEFT_CENTER, 11.5, false, t.text, rect.right() - rect.left() - 488.0); }
    hover.on_hover_text(format!("{}\nYour song: {:.digits$} {}\nThe other: {:.digits$} {}{}", r.about, r.mine, r.unit, r.theirs, r.unit, r.remark.as_ref().map_or(String::new(), |x| format!("\nYours: {x}"))));
}
