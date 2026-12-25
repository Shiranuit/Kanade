//! Who made the sounds in a song, and the list of credits.

use std::path::PathBuf;
use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{Origin, SongId};
use kanade_studio::origins::{Sourced, What, names, note, title};
use crate::files::FileDialog;

use crate::app::{App, Shown};
use crate::look::*;

#[derive(Default)]
pub struct Origins {
    pub open: bool,
    list: Option<(SongId, u64, Arc<Vec<Sourced>>)>,
    /// What is being written about some sounds, and the folder it is to hold for in all songs.
    now: Option<(Vec<String>, Origin, Option<PathBuf>, bool)>,
}

const LICENCES: [&str; 9] = ["CC0", "CC BY 4.0", "CC BY 3.0", "CC BY-SA 4.0", "CC BY-NC 4.0", "MIT", "Public domain", "Own recording", "Bought, own terms"];

pub fn window(app: &mut App, ctx: &Context, s: &Shown) {
    if !app.origins.open { return }
    let mut open = true;
    Window::new("Where the sounds come from").open(&mut open).default_width(600.0).default_height(440.0).default_pos(ctx.content_rect().center() - vec2(300.0, 240.0)).collapsible(false).show(ctx, |ui| content(app, ui, s));
    app.origins.open = open;
    if !open { (app.origins.list, app.origins.now) = (None, None) }
}

fn content(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    let revision = s.song.lock().revision();
    let list = match &app.origins.list {
        Some((id, n, l)) if (*id, *n) == (s.id, revision) => l.clone(),
        _ => { let l = Arc::new(app.studio.origins(&s.p)); app.origins.list = Some((s.id, revision, l.clone())); l }
    };
    ui.add(Label::new(RichText::new("Before you publish music, know who made the sounds in it and what they allow. Kanade reads licences that lie beside the files; you can add the rest.").color(t.dim)).wrap());
    ui.horizontal(|ui| {
        if ui.button("Write the credits...").on_hover_text("A text with all makers and licences, to go with the music").clicked() {
            let (studio, p) = (app.studio.clone(), s.p.clone());
            app.work("Writing", move || match FileDialog::new().add_filter("Text", &["txt"]).set_file_name(format!("{} credits.txt", p.name)).save_file() {
                Some(f) => { std::fs::write(&f, studio.credits(&p))?; Ok(f) }
                None => kanade_core::fail(""),
            }, |app, f| app.toast(format!("Wrote {}", f.display()), false));
        }
        if ui.button("Look again").on_hover_text("After you put a licence beside the files").clicked() { app.origins.list = None }
    });
    ui.separator();
    ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
        if list.is_empty() { ui.label(RichText::new("Everything in this song was made in Kanade.").color(GOOD)); }
        for x in list.iter() {
            let on: Vec<&str> = x.tracks.iter().filter_map(|i| s.p.track(*i).ok()).map(|k| k.name.as_str()).collect();
            Frame::new().fill(t.raised).corner_radius(8).inner_margin(10).stroke(Stroke::new(1.0, t.line)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let (word, color) = match &x.origin {
                        None if x.what == What::Plugin => ("Plugin: its own terms", t.dim),
                        None => ("Unknown origin", WARM),
                        Some(o) if o.terms().unknown || o.terms().no_sale || o.terms().no_changes || o.terms().alike => (o.terms().words(), WARM),
                        Some(o) => (o.terms().words(), GOOD),
                    };
                    ui.add(Label::new(RichText::new(x.origin.as_ref().map_or_else(|| names(&x.names, 2), |o| title(x, o))).family(bold())).truncate());
                    ui.label(RichText::new(word).size(11.5).color(color));
                });
                if let Some(o) = &x.origin {
                    let line = [&o.maker, &o.licence, &o.link].into_iter().filter(|v| !v.trim().is_empty()).cloned().collect::<Vec<_>>().join("   ");
                    ui.add(Label::new(RichText::new(line).size(12.0)).wrap());
                }
                let r = ui.add(Label::new(RichText::new(format!("{} on {}", names(&x.names, 3), on.join(", "))).size(11.5).color(t.faint)).wrap());
                if let Some(f) = &x.from { r.on_hover_text(format!("Read from {}", f.display())); }
                if app.origins.now.as_ref().is_some_and(|n| n.0 == x.names) { write(app, ui, s) }
                else if ui.small_button(if x.origin.is_some() { "Change..." } else { "Note where it comes from..." }).clicked() {
                    app.origins.now = Some((x.names.clone(), x.origin.clone().unwrap_or_default(), x.folder.clone(), false));
                }
            });
        }
    });
}

fn write(app: &mut App, ui: &mut Ui, s: &Shown) {
    let Some((of, mut o, folder, mut everywhere)) = app.origins.now.take() else { return };
    let mut stay = true;
    Grid::new("origin").num_columns(2).spacing(vec2(12.0, 5.0)).show(ui, |ui| {
        let row = |ui: &mut Ui, name: &str, x: &mut String, hint: &str| { ui.label(name); ui.add(TextEdit::singleline(x).hint_text(hint).desired_width(330.0)); };
        row(ui, "Name", &mut o.title, "of the collection of sounds"); ui.end_row();
        row(ui, "Made by", &mut o.maker, ""); ui.end_row();
        ui.label("Licence");
        ui.horizontal(|ui| {
            ui.add(TextEdit::singleline(&mut o.licence).desired_width(200.0));
            ComboBox::from_id_salt("licences").selected_text("Usual ones").width(120.0).show_ui(ui, |ui| for l in LICENCES { if ui.selectable_label(o.licence == l, l).on_hover_text(kanade_core::Terms::of(l).words()).clicked() { o.licence = l.into() } });
        });
        ui.end_row();
        row(ui, "Found at", &mut o.link, "https://..."); ui.end_row();
        row(ui, "Note", &mut o.note, ""); ui.end_row();
    });
    if let Some(f) = &folder { ui.checkbox(&mut everywhere, format!("For everything in {}, in all songs", f.file_name().unwrap_or_default().to_string_lossy())).on_hover_text(f.display().to_string()); }
    ui.horizontal(|ui| {
        if ui.button("Keep").clicked() {
            stay = false;
            let o = Origin { of: vec![], ..o.clone() };
            match (&folder, everywhere) {
                (Some(f), true) => if let Err(e) = app.studio.everywhere_from(f, o) { app.toast(e.0, true) },
                _ => { app.edit(s, "Note where sounds come from", |p| { note(p, &of, o); Ok(()) }); }
            }
            app.origins.list = None;
        }
        if ui.button("Cancel").clicked() { stay = false }
    });
    if stay { app.origins.now = Some((of, o, folder, everywhere)) }
}
