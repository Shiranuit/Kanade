//! What an instrument sounds like, in words, and what can be put right about it.

use eframe::egui::*;
use kanade_core::{Author, Id, Instrument, SongId};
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
}

/// Opens the window and listens to a track's instrument.
pub fn listen(app: &mut App, s: &Shown, track: Id) {
    let e = &mut app.ear;
    if e.track != Some((s.id, track)) { (e.found, e.corrected) = (None, vec![]) }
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
        for l in &e.corrected { ui.label(RichText::new(l).color(th().dim).size(12.0)); }
        ui.separator();
        let recordings = matches!(t.instrument().map(|i| &**i), Some(Instrument::Sampler { zones, .. }) if zones.iter().any(|z| !z.one_shot));
        let mut do_it = None;
        ui.add_enabled_ui(!app.ear.busy, |ui| ui.horizontal(|ui| {
            if ui.button("Listen again").clicked() { listen(app, s, t.id) }
            if ui.checkbox(&mut app.ear.effects, "With its effects").changed() { listen(app, s, t.id) }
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
