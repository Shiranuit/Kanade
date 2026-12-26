//! What an instrument sounds like, in words, and what can be put right about it.

use eframe::egui::*;
use kanade_core::{Author, Id, Instrument, SongId};
use kanade_studio::inside::Beside;
use kanade_studio::timbre::{Mend, Sound, Trial, words};

use crate::app::{App, Shown};
use crate::look::*;

#[derive(Default)]
pub struct Ear {
    open: bool,
    track: Option<(SongId, Id)>,
    effects: bool,
    busy: bool,
    /// What was found, for which track, and at which state of the song.
    found: Option<((SongId, Id), Vec<(f32, Option<Sound>)>)>,
    corrected: Vec<String>,
    /// The instrument beside a recording that was chosen.
    beside: Option<(String, Beside)>,
}

/// Opens the window and listens to a track's instrument.
pub fn listen(app: &mut App, s: &Shown, track: Id) {
    let e = &mut app.ear;
    if e.track != Some((s.id, track)) { (e.found, e.corrected, e.beside) = (None, vec![], None) }
    (e.open, e.track) = (true, Some((s.id, track)));
    if e.busy { return }
    e.busy = true;
    let (studio, id, trial) = (app.studio.clone(), s.id, Trial { effects: e.effects, ..Default::default() });
    app.work("Listening to a sound", move || Ok(studio.try_sound(id, track, &trial)), move |app, r| {
        app.ear.busy = false;
        match r {
            Ok(l) => app.ear.found = Some(((id, track), l)),
            Err(e) => app.toast(e.0, true),
        }
    });
}

/// Plays the note of a recording on the instrument and shows what differs.
pub fn compare(app: &mut App, s: &Shown, track: Id, file: std::path::PathBuf) {
    app.ear.busy = true;
    let (studio, id, trial) = (app.studio.clone(), s.id, Trial { effects: app.ear.effects, ..Default::default() });
    let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    app.work("Comparing with a recording", move || Ok(studio.beside_recording(id, track, &file, (None, None), &trial)), move |app, r| {
        app.ear.busy = false;
        match r {
            Ok(b) => app.ear.beside = Some((name, b)),
            Err(e) => app.toast(e.0, true),
        }
    });
}

/// The overtones of both, side by side: how strong each is.
fn overtones(ui: &mut Ui, b: &Beside) {
    let t = th();
    let (mine, real) = (t.accent, Color32::from_rgb(92, 158, 222));
    ui.horizontal(|ui| for (c, text) in [(mine, "This instrument"), (real, "The recording")] {
        let (r, _) = ui.allocate_exact_size(vec2(10.0, 14.0), Sense::hover());
        ui.painter().rect_filled(Rect::from_center_size(r.center(), Vec2::splat(9.0)), 2.0, c);
        ui.label(RichText::new(text).size(12.0).color(t.dim));
        ui.add_space(8.0);
    });
    let (r, q) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::hover());
    let p = ui.painter();
    let n = b.mine.overtones.len().max(b.real.overtones.len()).min(16);
    if n == 0 { return }
    let floor = r.bottom() - 14.0;
    let wide = r.width() / n as f32;
    p.line_segment([pos2(r.left(), floor), pos2(r.right(), floor)], Stroke::new(1.0, t.line));
    let tall = |o: Option<&kanade_studio::inside::Overtone>| o.map_or(0.0, |o| ((o.level + 50.0) / 50.0).clamp(0.02, 1.0)) * (floor - r.top());
    for i in 0..n {
        let x = r.left() + wide * i as f32;
        let bar = (wide * 0.5 - 4.0).min(11.0);
        for (k, (list, color)) in [(&b.mine.overtones, mine), (&b.real.overtones, real)].into_iter().enumerate() {
            let left = x + wide / 2.0 + if k == 0 { -bar - 1.0 } else { 1.0 };
            p.rect_filled(Rect::from_min_max(pos2(left, floor - tall(list.get(i))), pos2(left + bar, floor)), CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 }, color);
        }
        p.text(pos2(x + wide / 2.0, r.bottom()), Align2::CENTER_BOTTOM, i + 1, FontId::proportional(10.0), t.dim);
    }
    if let Some(m) = q.hover_pos() {
        let i = (((m.x - r.left()) / wide) as usize).min(n - 1);
        let say = |l: &[kanade_studio::inside::Overtone]| l.get(i).map_or("nothing".into(), |o| format!("{:.0} dB, moves {:.1} dB, noise beside it {:.0} dB", o.level, o.moves, o.noise));
        q.on_hover_text_at_pointer(format!("Overtone {}\nThis instrument: {}\nThe recording: {}", i + 1, say(&b.mine.overtones), say(&b.real.overtones)));
    }
}

fn mend(app: &mut App, s: &Shown, track: Id, m: Mend) {
    app.ear.busy = true;
    let (studio, id) = (app.studio.clone(), s.id);
    app.work("Correcting recordings", move || Ok(studio.mend(id, track, m, &Author::User)), move |app, r| {
        app.ear.busy = false;
        match r {
            Ok(l) => {
                app.ear.corrected = l;
                if let Some(s) = app.shown() && s.id == id { listen(app, &s, track) }
            }
            Err(e) => app.toast(e.0, true),
        }
    });
}

pub fn window(app: &mut App, ctx: &Context, s: &Shown) {
    if !app.ear.open { return }
    let Some(t) = app.ear.track.filter(|t| t.0 == s.id).and_then(|t| s.p.track(t.1).ok()) else { app.ear.open = false; return };
    let mut open = true;
    Window::new(format!("What {} sounds like", t.name)).id(eframe::egui::Id::unique("ear")).open(&mut open).default_width(480.0).default_pos(ctx.content_rect().center() - vec2(240.0, 220.0)).resizable(false).collapsible(false).show(ctx, |ui| {
        ui.set_width(480.0);
        let e = &app.ear;
        match &e.found {
            Some((of, l)) if e.track == Some(*of) => for line in words(l).lines() {
                let warn = ["OUT OF TUNE", "UNEVEN", "SILENT"].iter().find(|w| line.starts_with(*w));
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(8.0, 16.0), Sense::hover());
                    dot(ui.painter(), r.center(), 2.5, if warn.is_some() { WARM } else { th().dim });
                    let x = match warn { Some(w) => { let rest = line[w.len()..].trim_start_matches(':'); format!("{}{}:{rest}", &w[..1], w[1..].to_lowercase()) } None => line.trim_start_matches("- ").to_owned() };
                    ui.add(Label::new(RichText::new(x).color(if warn.is_some() { WARM } else { th().text })).wrap());
                });
            },
            _ => { ui.label("A few single notes are being tried, for nobody to hear..."); }
        }
        ui.add_space(6.0);
        if let Some((name, b)) = &e.beside {
            ui.separator();
            ui.label(RichText::new(format!("Beside {name}")).strong());
            overtones(ui, b);
            let l = kanade_studio::inside::differences(&b.mine, &b.real);
            if l.is_empty() { ui.label("No difference stands out."); }
            ScrollArea::vertical().max_height(230.0).show(ui, |ui| for (what, todo) in &l {
                ui.add(Label::new(RichText::new(what).color(th().text)).wrap());
                ui.add(Label::new(RichText::new(format!("Try: {todo}")).color(th().dim).size(12.0)).wrap());
                ui.add_space(4.0);
            });
        }
        for l in &e.corrected { ui.label(RichText::new(l).color(th().dim).size(12.0)); }
        ui.separator();
        let recordings = matches!(t.instrument().map(|i| &**i), Some(Instrument::Sampler { zones, .. }) if zones.iter().any(|z| !z.one_shot));
        let mut do_it = None;
        ui.add_enabled_ui(!app.ear.busy, |ui| ui.horizontal(|ui| {
            if ui.button("Listen again").clicked() { listen(app, s, t.id) }
            if ui.checkbox(&mut app.ear.effects, "With its effects").changed() { listen(app, s, t.id) }
            if ui.button("Compare...").on_hover_text("Choose a recording of one note of the real instrument, to see what differs and what would help").clicked() {
                let (id, song) = (t.id, s.id);
                app.work("Choosing", || crate::files::FileDialog::new().add_filter("Sound", &kanade_studio::mapping::ENDINGS).pick_file().ok_or(kanade_core::Error(String::new())), move |app, f| {
                    if let Some(s) = app.shown().filter(|s| s.id == song) { compare(app, &s, id, f) }
                });
            }
            if recordings {
                ui.separator();
                if ui.button("Tune").on_hover_text("Correct recordings that are out of tune or an octave off").clicked() { do_it = Some(Mend { tune: true, ..Default::default() }) }
                if ui.button("Even out").on_hover_text("Make notes equally loud that are struck equally hard").clicked() { do_it = Some(Mend { even: true, ..Default::default() }) }
                if ui.button("Speak at once").on_hover_text("Leave out slow beginnings, so that notes are on time. Good for melodies").clicked() { do_it = Some(Mend { prompt: true, ..Default::default() }) }
            }
        }));
        if let Some(m) = do_it { mend(app, s, t.id, m) }
    });
    app.ear.open &= open;
}
