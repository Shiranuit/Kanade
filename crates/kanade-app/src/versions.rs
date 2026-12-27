//! What assistants propose, how the song was before, and alternatives for parts of it.

use std::collections::HashMap;
use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{Author, Change, Choice, Clip, Id, Note, Part, Project, SongId, Spot, Track, differences, note_changes, replaced};
use kanade_studio::drafts::Proposal;

use crate::app::{App, Shown, Tab};
use crate::comments::{ago, go};
use crate::dialogs::Rename;
use crate::look::*;

#[derive(Default)]
pub struct Versions {
    proposals: Option<(SongId, u64, Arc<Vec<Proposal>>)>,
    /// Proposals the window has shown the user.
    told: Vec<SongId>,
    /// The one that is drawn into the song.
    pub looked: Option<SongId>,
    sketch: Option<(SongId, u64, Arc<Sketch>)>,
    /// The single change that is heard by itself, and of which proposal.
    only: Option<(SongId, Part)>,
    /// What the user writes to the assistant with an answer.
    say: String,
    /// The version whose differences are listed, for one state of the song.
    differs: Option<(Id, u64, Arc<Vec<Change>>)>,
}

/// What a proposal would do to a place in the song.
#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    New,
    Gone,
    /// It stays where it is, and its notes change.
    Inside,
}

/// A proposal as it is drawn into the song.
pub struct Sketch {
    pub id: SongId,
    pub name: String,
    pub by: Author,
    pub song: Arc<Project>,
    /// Tracks the song does not have yet, but for shared ones.
    pub tracks: Vec<Track>,
    pub clips: Vec<(Clip, Mark)>,
    /// New notes and notes that go, for each pattern.
    pub notes: HashMap<Id, (Vec<Note>, Vec<Note>)>,
}

impl Sketch {
    fn new(p: &Proposal, old: &Project) -> Self {
        let new = &p.song;
        let mut notes = HashMap::new();
        for q in &old.patterns {
            if let Ok(x) = new.pattern(q.id) && x.notes != q.notes { notes.insert(q.id, note_changes(&q.notes, &x.notes)); }
        }
        let mut clips = vec![];
        for c in &new.clips {
            match old.clip(c.id) {
                Ok(o) if o == c => if c.pattern().is_some_and(|q| notes.contains_key(&q)) { clips.push((c.clone(), Mark::Inside)) },
                _ => clips.push((c.clone(), Mark::New)),
            }
        }
        clips.extend(old.clips.iter().filter(|c| new.clip(c.id).ok() != Some(*c)).map(|c| (c.clone(), Mark::Gone)));
        Self { id: p.id, name: p.name.clone(), by: p.by.clone(), song: new.clone(), tracks: new.rows().filter(|t| old.track(t.id).is_err()).cloned().collect(), clips, notes }
    }
    /// The same change for one of its notes: it comes, and what it replaces goes; or one goes for good.
    pub fn single(&self, pattern: Id, new: Option<Note>, gone: Option<Note>) -> Part {
        let old = new.as_ref().and_then(|n| replaced(n, self.notes.get(&pattern).map_or(&[], |x| &x.1))).or(gone);
        Part::Notes { pattern, gone: old.into_iter().collect(), new: new.into_iter().collect() }
    }
    /// Notes that go without another in their place.
    pub fn only_gone(&self, pattern: Id) -> Vec<Note> {
        let Some((new, gone)) = self.notes.get(&pattern) else { return vec![] };
        let taken: Vec<Note> = new.iter().filter_map(|n| replaced(n, gone)).collect();
        gone.iter().filter(|n| !taken.contains(n)).copied().collect()
    }
}

impl App {
    pub fn proposals(&mut self, s: &Shown) -> Arc<Vec<Proposal>> {
        let stamp = self.studio.proposals_stamp(s.id);
        if let Some((id, n, l)) = &self.versions.proposals && (*id, *n) == (s.id, stamp) { return l.clone() }
        let list = Arc::new(self.studio.proposals(s.id));
        let stamp = self.studio.proposals_stamp(s.id);
        self.versions.proposals = Some((s.id, stamp, list.clone()));
        let mut first = true;
        for p in list.iter().filter(|p| p.ready && !p.changes.is_empty()) {
            if self.versions.told.contains(&p.id) { continue }
            self.versions.told.push(p.id);
            // The first of what is new is drawn, so that something can be seen before anything is pressed.
            if std::mem::take(&mut first) && !list.iter().any(|x| Some(x.id) == self.versions.looked) { self.versions.looked = Some(p.id) }
        }
        list
    }

    /// The proposal that is drawn into the song, if there is one.
    pub fn sketch(&mut self, s: &Shown) -> Option<Arc<Sketch>> {
        let id = self.versions.looked?;
        let list = self.proposals(s);
        let p = list.iter().find(|p| p.id == id)?;
        let stamp = self.studio.proposals_stamp(s.id);
        if let Some((i, n, k)) = &self.versions.sketch && (*i, *n) == (id, stamp) { return Some(k.clone()) }
        let k = Arc::new(Sketch::new(p, &s.p));
        self.versions.sketch = Some((id, stamp, k.clone()));
        Some(k)
    }

    /// Hears a version or a proposal in place of the song. Measuring how loud they are takes a moment the first time.
    fn hear(&mut self, s: &Shown, id: Id, other: Arc<Project>) {
        let (studio, song) = (self.studio.clone(), s.id);
        self.work("Making both equally loud", move || studio.hear(song, Some((id, other))), |_, _| ());
    }

    /// Draws a proposal into the song and plays it. Playing goes on where it is, or begins a bar before the first change.
    fn try_idea(&mut self, s: &Shown, p: &Proposal) {
        (self.versions.looked, self.versions.only) = (Some(p.id), None);
        self.hear(s, p.id, p.song.clone());
        if !s.status.playing {
            let bar = s.p.beats_per_bar as f64;
            s.live.play(p.begins().map(|b| ((b / bar).floor() * bar - bar).max(0.0)));
        }
    }
    /// Hears one change by itself.
    fn try_part(&mut self, s: &Shown, p: &Proposal, c: &Change) {
        match self.studio.with_parts(p.id, std::slice::from_ref(&c.part)) {
            Ok(song) => {
                (self.versions.looked, self.versions.only) = (Some(p.id), Some((p.id, c.part.clone())));
                self.hear(s, p.id, song);
                let bar = s.p.beats_per_bar as f64;
                if let Some((from, _)) = c.beats { s.live.play(Some(((from / bar).floor() * bar - bar).max(0.0))) } else if !s.status.playing { s.live.play(None) }
            }
            Err(e) => self.toast(e.0, true),
        }
    }
    pub fn only_the_song(&mut self, s: &Shown) {
        (self.versions.looked, self.versions.only) = (None, None);
        if s.status.other.is_some() { s.live.hear(None) }
    }
    /// Takes one note of a proposal, or refuses it.
    pub fn answer_part(&mut self, s: &Shown, id: SongId, yes: bool, part: Part) {
        answer(self, s, id, yes, Some(part), "")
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
    let idea = app.proposals(s).iter().find(|p| p.id == now).map(|p| if app.versions.only.as_ref().is_some_and(|o| o.0 == p.id) { "You hear the song with one change".to_owned() } else if p.name.is_empty() { "You hear the song with the changes".into() } else { format!("You hear \"{}\"", p.name) });
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(idea.unwrap_or_else(|| if now == 0 { "You hear the song itself" } else { "You hear another version" }.into())).color(t.accent).family(bold())).on_hover_text("Both play equally loud, so that the louder one does not seem better");
        if ui.button("Back to the song").clicked() { app.only_the_song(s) }
    });
}

/// Two buttons to switch between the song and something else while it plays.
fn turn(app: &mut App, ui: &mut Ui, s: &Shown, id: Id, name: &str, other: &Arc<Project>) {
    let t = th();
    let on = s.status.other == Some(id);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        let b = |text: &str, on: bool| Button::new(RichText::new(text).size(12.0).color(if on { t.on_accent } else { t.text })).fill(if on { t.accent } else { lift(t.raised, 10) }).truncate();
        if ui.add(b("The song", !on)).clicked() && on { app.only_the_song(s) }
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
    if list.is_empty() { hint(ui, if s.p.ask { "Nothing waits for an answer." } else { "Ask your assistant for ideas: \"Give me three ideas for a bass here\". You hear each one before you choose." }) }
    let mut before: Option<&Proposal> = None;
    for p in list.iter() {
        // What an assistant asks about all of its ideas stands above them once.
        if !p.about.is_empty() && before.is_none_or(|b| (&b.by, &b.about) != (&p.by, &p.about)) { ui.add(Label::new(RichText::new(&p.about).family(bold())).wrap()); }
        before = Some(p);
        let several = list.iter().filter(|x| x.by == p.by).count() > 1;
        Frame::new().fill(t.raised).stroke(Stroke::new(1.0, if app.versions.looked == Some(p.id) { t.accent } else if p.ready { mix(t.accent, t.bg, 0.6) } else { t.line })).corner_radius(8).inner_margin(10).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(p.by.to_string()).family(bold()).color(GOOD));
                if !p.name.is_empty() { ui.label(RichText::new(&p.name).family(bold())); }
                if !p.ready { ui.label(RichText::new("is still working on this").size(11.5).color(t.faint)); }
            });
            if !p.text.is_empty() { ui.add(Label::new(&p.text).wrap()); }
            let on = s.status.other == Some(p.id);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let b = |text: &str, on: bool| Button::new(RichText::new(text).size(12.0).color(if on { t.on_accent } else { t.text })).fill(if on { t.accent } else { lift(t.raised, 10) }).truncate();
                if ui.add(b("The song", !on)).clicked() { app.only_the_song(s) }
                if ui.add(b(p.title(), on)).on_hover_text("Goes on at the same place, equally loud").clicked() { app.try_idea(s, p) }
            });
            for (i, c) in p.changes.iter().enumerate() {
                let (r, x) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
                let (yes, no) = (Rect::from_center_size(r.right_center() - vec2(35.0, 0.0), vec2(22.0, 19.0)), Rect::from_center_size(r.right_center() - vec2(11.0, 0.0), vec2(22.0, 19.0)));
                let alone = Rect::from_center_size(r.right_center() - vec2(59.0, 0.0), vec2(22.0, 19.0));
                let heard = on && app.versions.only.as_ref().is_some_and(|o| o.0 == p.id && o.1 == c.part);
                label(ui.painter(), &c.text, r.left_center(), Align2::LEFT_CENTER, 12.0, heard, if heard { t.accent } else if x.hovered() { t.text } else { mix(t.text, t.dim, 0.4) }, r.width() - 76.0);
                if x.on_hover_text(&c.text).on_hover_cursor(CursorIcon::PointingHand).clicked() { place(app, s, c) }
                if sign(ui, alone, (p.id, i, "alone"), if heard { t.accent } else { t.dim }, &[(-3.0, -4.0), (4.0, 0.0), (-3.0, 4.0), (-3.0, -4.0)]).on_hover_text("Hear the song with only this change").clicked() { app.try_part(s, p, c) }
                if sign(ui, yes, (p.id, i, "yes"), GOOD, &[(-4.0, 0.0), (-1.0, 3.5), (4.5, -3.5)]).on_hover_text("Accept only this").clicked() { answer(app, s, p.id, true, Some(c.part.clone()), "") }
                if sign(ui, no, (p.id, i, "no"), BAD, &[(-3.5, -3.5), (3.5, 3.5), (0.0, 0.0), (3.5, -3.5), (-3.5, 3.5)]).on_hover_text("Refuse only this").clicked() { answer(app, s, p.id, false, Some(c.part.clone()), "") }
            }
            if p.changes.is_empty() { hint(ui, "Nothing is changed yet.") }
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(!p.changes.is_empty(), Button::new(RichText::new(if several { "Choose this one" } else { "Accept all" }).color(t.on_accent).family(bold())).fill(t.accent)).on_hover_text(if several { "It goes into the song, and the other ideas go" } else { "It goes into the song" }).clicked() { answer(app, s, p.id, true, None, "") }
                more(app, ui, s, p);
                let no = ui.button(if several { "Not this one..." } else { "Refuse..." });
                if let Some(why) = words(app, &no, "Why not? Your assistant reads it. You can leave this empty", "Refuse") { answer(app, s, p.id, false, None, &why) }
            });
        });
    }
}

fn answer(app: &mut App, s: &Shown, id: SongId, yes: bool, one: Option<Part>, say: &str) {
    if s.status.other.is_some() { s.live.hear(None) }
    app.versions.only = None;
    let parts = one.map(|c| vec![c]);
    let r = if yes { app.studio.accept(id, parts.as_deref(), say) } else { app.studio.refuse(id, parts.as_deref(), say) };
    if let Err(e) = r { app.toast(e.0, true) }
}

/// A small window at a button for a few words to the assistant. Gives them once they are sent.
fn words(app: &mut App, from: &Response, hint: &str, send: &str) -> Option<String> {
    let mut sent = false;
    if from.clicked() { app.versions.say.clear() }
    Popup::menu(from).close_behavior(PopupCloseBehavior::CloseOnClickOutside).width(300.0).show(|ui| {
        let e = ui.add(TextEdit::multiline(&mut app.versions.say).hint_text(hint).desired_rows(2).desired_width(290.0).return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)));
        if from.clicked() { e.request_focus() }
        sent = ui.add(Button::new(RichText::new(send).color(th().on_accent).family(bold())).fill(th().accent)).on_hover_text("Enter").clicked() || (e.has_focus() && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift));
        if sent { ui.close() }
    });
    sent.then(|| std::mem::take(&mut app.versions.say))
}

fn more(app: &mut App, ui: &mut Ui, s: &Shown, p: &Proposal) {
    let b = ui.button("More like this...").on_hover_text("Keeps everything as it is, and asks for more ideas of this kind");
    let Some(say) = words(app, &b, "What should be different? You can leave this empty", "Ask for more") else { return };
    match app.studio.more_like(p.id, &say) {
        Ok(()) if app.studio.together.waiting().contains(&(p.by.clone(), s.id)) => app.toast(format!("{} makes more", p.by), false),
        Ok(()) => app.toast(format!("{} does not wait for you now. Tell it in its own window to go on; it knows what you wrote", p.by), false),
        Err(e) => app.toast(e.0, true),
    }
}

/// What the bar over the song needs, when an assistant offers something.
pub fn offered(app: &mut App, s: &Shown) -> bool {
    app.proposals(s).iter().any(|p| p.ready && !p.changes.is_empty())
}

/// The bar over the song: hear what an assistant offers, one after the other, and choose.
pub fn offer(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = th();
    let all = app.proposals(s);
    let ready: Vec<&Proposal> = all.iter().filter(|p| p.ready && !p.changes.is_empty()).collect();
    // One assistant after the other.
    let Some(by) = ready.iter().find(|p| app.versions.looked == Some(p.id)).or(ready.first()).map(|p| p.by.clone()) else { return };
    let list: Vec<&Proposal> = ready.into_iter().filter(|p| p.by == by).collect();
    ui.painter().rect_filled(r, 0.0, mix(t.accent, t.bg, 0.88));
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, mix(t.accent, t.bg, 0.6)));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 5.0))).id_salt("offer").layout(Layout::right_to_left(Align::Center)));
    let ui = &mut ui;
    ui.spacing_mut().item_spacing.x = 6.0;
    let now = list.iter().find(|p| app.versions.looked == Some(p.id)).copied();
    let several = list.len() > 1;

    if ui.button("Details").on_hover_text("Every single change, to hear and to accept by itself").clicked() { app.view(s).tab = Some(Tab::Versions) }
    let no = ui.button(if several { "None of these..." } else { "Refuse..." });
    if let Some(why) = words(app, &no, "Why not? Your assistant reads it. You can leave this empty", "Refuse") {
        app.only_the_song(s);
        if let Err(e) = app.studio.refuse_all(s.id, &by, &why) { app.toast(e.0, true) }
    }
    if let Some(p) = now {
        more(app, ui, s, p);
        let yes = Button::new(RichText::new(if several { "Choose this one" } else { "Accept" }).color(t.on_accent).family(bold())).fill(t.accent);
        if ui.add(yes).on_hover_text("It goes into the song. You can undo that").clicked() { answer(app, s, p.id, true, None, "") }
    }
    let rest = ui.available_rect_before_wrap();
    ui.scope_builder(UiBuilder::new().max_rect(rest).layout(Layout::left_to_right(Align::Center)), |ui| {
        dot(ui.painter(), ui.available_rect_before_wrap().left_center() + vec2(5.0, 0.0), 3.5, GOOD);
        ui.add_space(14.0);
        ui.label(RichText::new(by.to_string()).family(bold()).color(GOOD));
        let ask = match &list[..] { [one] if !one.text.is_empty() => one.text.clone(), [_] => "proposes changes".into(), l if !l[0].about.is_empty() => l[0].about.clone(), l => format!("offers {} ideas", l.len()) };
        let most = (rest.width() * 0.34).max(60.0);
        ui.scope(|ui| { ui.set_max_width(most); ui.add(Label::new(RichText::new(&ask).color(t.text)).truncate()).on_hover_text(ask) });
        if app.studio.together.waiting().iter().any(|w| w.0 == by) { ui.label(RichText::new("waits for you").size(11.5).color(WARM)); }
        ui.add_space(6.0);
        ScrollArea::horizontal().id_salt("ideas").auto_shrink([false, true]).scroll_bar_visibility(scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| ui.horizontal_centered(|ui| {
            let chip = |ui: &mut Ui, text: &str, on: bool, heard: bool| {
                let text = if heard { format!("\u{25b6} {text}") } else { text.to_owned() };
                ui.add(Button::new(RichText::new(text).color(if on { t.on_accent } else { t.text }).family(if on { bold() } else { FontFamily::Proportional })).fill(if on { t.accent } else { lift(t.raised, 10) }))
            };
            let plays = |id: Option<SongId>| s.status.playing && s.status.other == id;
            if chip(ui, "The song", now.is_none(), plays(None)).on_hover_text("As it is, without any of this").clicked() { app.only_the_song(s) }
            for p in &list {
                let on = now.is_some_and(|n| n.id == p.id);
                let about = if p.text.is_empty() || !several { p.changes.iter().take(8).map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n") } else { p.text.clone() };
                if chip(ui, p.title(), on, plays(Some(p.id))).on_hover_text(format!("{about}\n\nClick to hear and see it. All are equally loud")).clicked() {
                    if plays(Some(p.id)) && app.versions.only.is_none() { s.live.stop() } else { app.try_idea(s, p) }
                }
            }
        }));
    });
}

/// Outlines something that is not in the song yet.
pub fn dashed(p: &Painter, r: Rect, c: Color32) {
    if !p.clip_rect().intersects(r) { return }
    let r = r.intersect(p.clip_rect().expand(20.0));
    let path = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    p.extend(Shape::dashed_line(&path, Stroke::new(1.5, c), 5.0, 3.5));
}
/// Strikes something out that would go.
pub fn struck(p: &Painter, r: Rect) {
    // It steps back into the dark, so that what comes in its place can be read above it.
    p.rect_filled(r, 2.0, alpha(th().bg, 165));
    p.rect(r, 2.0, alpha(BAD, 40), Stroke::new(1.0, alpha(BAD, 170)), StrokeKind::Inside);
    let c = r.intersect(p.clip_rect());
    if !c.is_positive() { return }
    let line = if r.height() < 26.0 { [c.left_center(), c.right_center()] } else { [c.left_bottom(), c.right_top()] };
    p.line_segment(line, Stroke::new(1.5, BAD));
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
