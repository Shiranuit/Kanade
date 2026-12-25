//! What assistants propose, how the song was before, and alternatives for parts of it.

use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{Change, Choice, Id, Project, SongId, Spot, differences};
use kanade_studio::drafts::Proposal;

use crate::app::{App, Shown, Tab};
use crate::comments::{ago, go};
use crate::dialogs::Rename;
use crate::look::*;

#[derive(Default)]
pub struct Versions {
    proposals: Option<(SongId, u64, Arc<Vec<Proposal>>)>,
    /// Proposals the user has been told about.
    told: Vec<SongId>,
    /// The version whose differences are listed, for one state of the song.
    differs: Option<(Id, u64, Arc<Vec<Change>>)>,
}

impl App {
    pub fn proposals(&mut self, s: &Shown) -> Arc<Vec<Proposal>> {
        let stamp = self.studio.proposals_stamp(s.id);
        if let Some((id, n, l)) = &self.versions.proposals && (*id, *n) == (s.id, stamp) { return l.clone() }
        let list = Arc::new(self.studio.proposals(s.id));
        let stamp = self.studio.proposals_stamp(s.id);
        self.versions.proposals = Some((s.id, stamp, list.clone()));
        for p in list.iter().filter(|p| p.ready && !p.changes.is_empty()) {
            if self.versions.told.contains(&p.id) { continue }
            self.versions.told.push(p.id);
            self.toast(format!("{} proposes: {}. See Versions", p.by, if p.text.is_empty() { "changes" } else { &p.text }), false);
        }
        list
    }

    /// Hears a version or a proposal in place of the song. Measuring how loud they are takes a moment the first time.
    fn hear(&mut self, s: &Shown, id: Id, other: Arc<Project>) {
        let (studio, song) = (self.studio.clone(), s.id);
        self.work("Making both equally loud", move || studio.hear(song, Some((id, other))), |_, _| ());
    }
}

fn head(ui: &mut Ui, text: &str) {
    ui.add_space(8.0);
    ui.label(RichText::new(text).size(10.0).family(bold()).color(th().faint));
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).size(12.0).color(th().dim)).wrap());
}

pub fn show(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = th();
    ui.painter().rect_filled(r, 0.0, t.panel);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 6.0))).id_salt("versions"));
    ScrollArea::vertical().auto_shrink(false).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        heard(app, ui, s);
        proposals(app, ui, s);
        versions(app, ui, s);
        alternatives(app, ui, s);
        ui.add_space(16.0);
    });
}

/// While something else is heard: what, and the way back.
fn heard(app: &mut App, ui: &mut Ui, s: &Shown) {
    let Some(now) = s.status.other else { return };
    let t = th();
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(if now == 0 { "You hear the song itself" } else { "You hear another version" }).color(t.accent).family(bold())).on_hover_text("Both play equally loud, so that the louder one does not seem better");
        if ui.button("Back to the song").clicked() { s.live.hear(None) }
    });
    let _ = app;
}

/// Two buttons to switch between the song and something else while it plays.
fn turn(app: &mut App, ui: &mut Ui, s: &Shown, id: Id, name: &str, other: &Arc<Project>) {
    let t = th();
    let on = s.status.other == Some(id);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let b = |text: &str, on: bool| Button::new(RichText::new(text).size(12.0).color(if on { t.on_accent } else { t.text })).fill(if on { t.accent } else { lift(t.raised, 10) }).truncate();
        if ui.add(b("The song", !on)).clicked() && on { s.live.hear(None) }
        if ui.add(b(name, on)).on_hover_text("Goes on at the same place, equally loud").clicked() && !on {
            app.hear(s, id, other.clone());
            if !s.status.playing { s.live.play(None) }
        }
    });
}

/// A small button with a drawn sign.
fn sign(ui: &Ui, r: Rect, id: impl AsIdSalt, color: Color32, line: &[(f32, f32)]) -> Response {
    let hit = ui.interact(r, ui.scope_id().with(("sign", id)), Sense::click());
    if hit.hovered() { flat(ui.painter(), r, 5.0, alpha(color, 50)) }
    ui.painter().line(line.iter().map(|(x, y)| r.center() + vec2(*x, *y)).collect(), Stroke::new(1.8, color));
    hit
}

fn place(app: &mut App, s: &Shown, c: &Change) {
    let Some((from, to)) = c.beats else {
        if let Some(t) = c.track.filter(|t| s.p.track(*t).is_ok()) { app.choose(s, t) }
        return;
    };
    go(app, s, &Spot { tracks: c.track.into_iter().filter(|t| s.p.track(*t).is_ok()).collect(), pattern: None, from, to, keys: None });
}

fn proposals(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    head(ui, "PROPOSALS");
    let mut ask = s.p.ask;
    if ui.checkbox(&mut ask, "Assistants ask me first").on_hover_text("They do not change this song. What they do waits here until you accept or refuse it").changed() {
        app.edit(s, "Choose whether assistants ask first", |p| { p.ask = ask; Ok(()) });
    }
    let list = app.proposals(s);
    if s.p.ask && list.is_empty() { hint(ui, "Nothing waits for an answer.") }
    for p in list.iter() {
        Frame::new().fill(t.raised).stroke(Stroke::new(1.0, if p.ready { mix(t.accent, t.bg, 0.4) } else { t.line })).corner_radius(8).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(p.by.to_string()).family(bold()).color(GOOD));
                if !p.ready { ui.label(RichText::new("is still working on this").size(11.5).color(t.faint)); }
            });
            if !p.text.is_empty() { ui.add(Label::new(&p.text).wrap()); }
            turn(app, ui, s, p.id, "With these changes", &p.song);
            for (i, c) in p.changes.iter().enumerate() {
                let (r, x) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                let (yes, no) = (Rect::from_center_size(r.right_center() - vec2(35.0, 0.0), vec2(22.0, 19.0)), Rect::from_center_size(r.right_center() - vec2(11.0, 0.0), vec2(22.0, 19.0)));
                label(ui.painter(), &c.text, r.left_center(), Align2::LEFT_CENTER, 12.0, false, if x.hovered() { t.text } else { mix(t.text, t.dim, 0.4) }, r.width() - 52.0);
                if x.on_hover_text(&c.text).on_hover_cursor(CursorIcon::PointingHand).clicked() { place(app, s, c) }
                if sign(ui, yes, (p.id, i, true), GOOD, &[(-4.0, 0.0), (-1.0, 3.5), (4.5, -3.5)]).on_hover_text("Accept only this").clicked() { answer(app, s, p.id, true, Some(c)) }
                if sign(ui, no, (p.id, i, false), BAD, &[(-3.5, -3.5), (3.5, 3.5), (0.0, 0.0), (3.5, -3.5), (-3.5, 3.5)]).on_hover_text("Refuse only this").clicked() { answer(app, s, p.id, false, Some(c)) }
            }
            if p.changes.is_empty() { hint(ui, "Nothing is changed yet.") }
            ui.horizontal(|ui| {
                if ui.add_enabled(!p.changes.is_empty(), Button::new(RichText::new("Accept all").color(t.on_accent).family(bold())).fill(t.accent)).clicked() { answer(app, s, p.id, true, None) }
                if ui.button("Refuse all").clicked() { answer(app, s, p.id, false, None) }
            });
        });
    }
}

fn answer(app: &mut App, s: &Shown, id: SongId, yes: bool, one: Option<&Change>) {
    if s.status.other.is_some() { s.live.hear(None) }
    let parts = one.map(|c| vec![c.part.clone()]);
    let r = if yes { app.studio.accept(id, parts.as_deref()) } else { app.studio.refuse(id, parts.as_deref()) };
    if let Err(e) = r { app.toast(e.0, true) }
}

fn versions(app: &mut App, ui: &mut Ui, s: &Shown) {
    let t = th();
    head(ui, "VERSIONS");
    if ui.button("Keep the song as it is now...").on_hover_text("Under a name, to compare with or to come back to. It is saved with the song").clicked() {
        app.dialogs.rename = Some(Rename::Keep(format!("Version {}", s.p.versions.len() + 1)));
    }
    let revision = s.song.lock().revision();
    for v in s.p.versions.iter().rev() {
        Frame::new().fill(t.raised).stroke(Stroke::new(1.0, t.line)).corner_radius(8).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&v.name).family(bold()));
                ui.label(RichText::new(ago(v.at)).size(10.5).color(t.faint));
            });
            turn(app, ui, s, v.id, &v.name, &v.song);
            ui.horizontal_wrapped(|ui| {
                let open = app.versions.differs.as_ref().is_some_and(|d| d.0 == v.id);
                if ui.small_button("What differs").clicked() { app.versions.differs = (!open).then(|| (v.id, 0, Arc::default())) }
                if ui.small_button("Go back to it").on_hover_text("The song becomes what it was. You can undo that").clicked() { s.live.hear(None); app.edit(s, &format!("Go back to {}", v.name), |p| p.go_back(v.id)); }
                if ui.small_button("Rename").clicked() { app.dialogs.rename = Some(Rename::Version(v.id, v.name.clone())) }
                if ui.small_button("Remove").clicked() { app.edit(s, "Remove a version", |p| { p.versions.retain(|x| x.id != v.id); Ok(()) }); }
            });
            if let Some((id, n, list)) = &mut app.versions.differs && *id == v.id {
                if *n != revision { (*n, *list) = (revision, Arc::new(differences(&v.song, &s.p))) }
                let list = list.clone();
                if list.is_empty() { hint(ui, "The song is still the same.") }
                for c in list.iter() {
                    if ui.add(Label::new(RichText::new(&c.text).size(12.0).color(t.dim)).wrap().sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).clicked() { place(app, s, c) }
                }
            }
        });
    }
}

fn alternatives(app: &mut App, ui: &mut Ui, s: &Shown) {
    head(ui, "ALTERNATIVES");
    if s.p.choices.is_empty() { hint(ui, "Try several ideas for one part: choose blocks in the song, right-click, and choose \"Try alternatives here\".") }
    for c in &s.p.choices {
        Frame::new().fill(th().raised).stroke(Stroke::new(1.0, th().line)).corner_radius(8).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let bar = s.p.beats_per_bar as f64;
            if ui.add(Label::new(RichText::new(format!("{}, from bar {}", c.name, (c.from / bar + 1e-6) as u32 + 1)).family(bold())).truncate().sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Go there").clicked() {
                go(app, s, &Spot { tracks: c.tracks.clone(), pattern: None, from: c.from, to: c.to, keys: None });
            }
            options(app, ui, s, c);
        });
    }
}

/// Everything that can be done with the alternatives of one place.
fn options(app: &mut App, ui: &mut Ui, s: &Shown, c: &Choice) {
    let t = th();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        for (i, o) in c.options.iter().enumerate() {
            let on = i == c.now;
            let r = ui.add(Button::new(RichText::new(&o.name).size(12.0).color(if on { t.on_accent } else { t.text })).fill(if on { t.accent } else { lift(t.raised, 10) }));
            let r = r.on_hover_text(if on { "This one is heard. Right-click for more" } else { "Hear this one. Right-click for more" });
            if r.clicked() { app.edit(s, "Choose an alternative", |p| p.switch(c.id, i)); }
            r.context_menu(|ui| {
                if ui.button("Rename...").clicked() { app.dialogs.rename = Some(Rename::Alternative(c.id, i, o.name.clone())); ui.close(); }
                if ui.button("Remove").clicked() { app.edit(s, "Remove an alternative", |p| p.remove_option(c.id, i)); ui.close(); }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        let name = || (c.options.len() + 1..).map(|n| format!("Idea {n}")).find(|n| !c.options.iter().any(|o| o.name == *n)).unwrap_or_default();
        if ui.small_button("+ Copy").on_hover_text("Another alternative that begins like the one you hear. Change it freely").clicked() { app.edit(s, "Add an alternative", |p| p.add_option(c.id, &name(), false)); }
        if ui.small_button("+ Empty").clicked() { app.edit(s, "Add an alternative", |p| p.add_option(c.id, &name(), true)); }
        if ui.small_button("Variations").on_hover_text("Makes three variations of the notes you hear").clicked() {
            let seed = s.song.lock().revision();
            app.edit(s, "Make variations", |p| p.add_variations(c.id, 3, 0.45, seed));
        }
        if ui.small_button("Keep this one").on_hover_text("Decide for the one you hear. The others go").clicked() { app.edit(s, "Keep an alternative", |p| p.keep_choice(c.id)); }
    });
}

/// Begins alternatives for some bars of some tracks.
pub fn begin(app: &mut App, s: &Shown, tracks: Vec<Id>, from: f64, to: f64) {
    let name = tracks.first().and_then(|t| s.p.track(*t).ok()).map_or("Part".into(), |t| t.name.clone());
    let name = (1..).map(|i| if i == 1 { name.clone() } else { format!("{name} {i}") }).find(|n| !s.p.choices.iter().any(|c| c.name == *n)).unwrap_or_default();
    if app.edit(s, "Try alternatives", |p| { let c = p.add_choice(&name, tracks, from, to)?; p.add_option(c, "Idea 2", false) }).is_some() {
        app.view(s).tab = Some(Tab::Versions);
        app.toast("You hear \"Idea 2\" now, a copy to change freely", false);
    }
}

/// The marks over places with alternatives. `rows` gives the height of a track, `x_of` the place of a beat.
pub fn marks(app: &mut App, ui: &Ui, p: &Painter, s: &Shown, row: impl Fn(Id) -> Option<Rangef>, x_of: impl Fn(f64) -> f32) {
    let t = th();
    for c in &s.p.choices {
        let spans: Vec<Rangef> = c.tracks.iter().filter_map(|t| row(*t)).collect();
        let x = x_of(c.from)..=x_of(c.to);
        for y in &spans { p.rect_stroke(Rect::from_x_y_ranges(x.clone(), *y).shrink(0.5), 5.0, Stroke::new(1.0, alpha(WARM, 150)), StrokeKind::Inside); }
        let Some(low) = spans.iter().map(|y| y.max).max_by(f32::total_cmp) else { continue };
        let text = format!("{}  {} of {}", c.options[c.now].name, c.now + 1, c.options.len());
        let w = (text.chars().count() as f32 * 6.2 + 14.0).min(x_of(c.to) - x_of(c.from));
        let r = Rect::from_min_size(pos2(x_of(c.to) - w, low - 15.0), vec2(w, 15.0));
        if !p.clip_rect().intersects(r) || w < 20.0 { continue }
        let hit = ui.interact(r.intersect(p.clip_rect()), ui.scope_id().with(("alternatives", c.id)), Sense::click());
        flat(p, r, 5.0, if hit.hovered() { lift(WARM, 20) } else { WARM });
        label(p, text, r.center(), Align2::CENTER_CENTER, 10.5, false, t.bg, w - 6.0);
        let hit = hit.on_hover_text("Several alternatives lie here. Click to choose");
        Popup::menu(&hit).close_behavior(PopupCloseBehavior::CloseOnClickOutside).width(240.0).show(|ui| options(app, ui, s, c));
    }
}
