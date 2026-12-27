//! What assistants offer: a panel with a switch for every single change, and how the song looks with those that are on.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui::*;
use kanade_core::{Author, Change, Clip, Id, Note, Part, Project, Side, SongId, Spot, Track, differences, note_changes, replaced};
use kanade_studio::ideas::{Lit, Offer, Table};

use crate::app::{App, Shown, Tab};
use crate::look::*;

#[derive(Default)]
pub struct Ideas {
    table: Option<(SongId, u64, Arc<Table>)>,
    /// How it looks, for one state of the song and of what is on.
    sketch: Option<(Arc<Project>, Arc<Sketch>)>,
    /// Ideas the panel has opened for.
    told: HashSet<SongId>,
    /// Songs for which it is open.
    open: HashSet<SongId>,
    /// Ideas of which only the name is shown.
    folded: HashSet<SongId>,
    /// Comments that are being written, on one idea of a song or on all of them. They are sent with the decision.
    drafts: HashMap<(SongId, Option<SongId>), String>,
    /// The field that was just opened.
    fresh: Option<SongId>,
}

/// What would become of a place in the song.
#[derive(Clone, Copy, PartialEq)]
pub enum Mark {
    New,
    Gone,
    /// It stays where it is, and its notes change.
    Inside,
}

/// How the song on trial differs from the song, for drawing it.
pub struct Sketch {
    pub song: Arc<Project>,
    /// Tracks the song does not have yet, but for shared ones.
    pub tracks: Vec<Track>,
    pub clips: Vec<(Clip, Mark)>,
    /// New notes and notes that go, for each pattern.
    pub notes: HashMap<Id, (Vec<Note>, Vec<Note>)>,
    /// What is different about a track, in a word or two.
    pub tags: HashMap<Id, Vec<(String, Color32)>>,
    /// Every note as it is heard, once somebody asks.
    heard: std::sync::OnceLock<Arc<Vec<(Id, Note)>>>,
}

impl Sketch {
    fn new(new: &Arc<Project>, old: &Project) -> Self {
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
        let mut tags: HashMap<Id, Vec<(String, Color32)>> = HashMap::new();
        for c in differences(old, new) {
            for part in c.part.each() {
                if let Some((track, text)) = tag(part, old, new) { tags.entry(track).or_default().push((text, tint(part, new))) }
            }
        }
        // What falls silent or goes matters most, and stands where there is always room.
        tags.values_mut().for_each(|l| l.sort_by_key(|t| ![WARM, BAD].contains(&t.1)));
        Self { song: new.clone(), tracks: new.rows().filter(|t| old.track(t.id).is_err()).cloned().collect(), clips, notes, tags, heard: Default::default() }
    }
    pub fn heard(&self) -> Arc<Vec<(Id, Note)>> {
        self.heard.get_or_init(|| Arc::new(kanade_core::midi::song_notes(&self.song))).clone()
    }
}

/// A word or two about a change, for the track it is about.
fn tag(part: &Part, old: &Project, new: &Project) -> Option<(Id, String)> {
    let text = match part {
        Part::Track(t) => return Some((*t, if new.track(*t).is_ok() { "New track" } else { "Removed" }.into())),
        Part::Pattern(q) => {
            let track = new.clips.iter().chain(&old.clips).find(|c| c.pattern() == Some(*q))?.track;
            // A track that comes or goes says enough by itself.
            if old.track(track).is_err() || new.track(track).is_err() { return None }
            return Some((track, match (old.pattern(*q), new.pattern(*q)) {
                (Ok(a), Ok(b)) => { let (x, y) = note_changes(&a.notes, &b.notes); format!("+{} -{} notes", x.len(), y.len()) }
                (Err(_), Ok(b)) => format!("+{} notes", b.notes.len()),
                (Ok(a), _) => format!("-{} notes", a.notes.len()),
                _ => return None,
            }));
        }
        Part::Side(t, side) => {
            let (a, b) = (old.track(*t).ok()?, new.track(*t).ok()?);
            (*t, match side {
                Side::Look => "Name or colour".into(),
                Side::Sound => "New sound".into(),
                Side::Level => format!("{:+.1} dB", b.gain_db - a.gain_db),
                Side::Pan => if b.pan < a.pan { "To the left" } else { "To the right" }.into(),
                Side::Mute => if b.mute { "Muted" } else { "Not muted" }.into(),
                Side::Switches | Side::Order => return None,
                Side::Sends => "Sends".into(),
                Side::Layer => "Layer".into(),
                Side::Effect(e) => {
                    let of = |k: &Track| k.effects.iter().find(|x| x.id == *e).map(|x| x.kind.name().to_owned());
                    match (of(a), of(b)) { (None, Some(n)) => format!("+ {n}"), (Some(n), None) => format!("- {n}"), (_, n) => n? }
                }
            })
        }
        _ => return None,
    };
    Some(text)
}

/// Green for what comes, red for what goes, yellow for what falls silent.
fn tint(part: &Part, new: &Project) -> Color32 {
    let come = |b: bool| if b { GOOD } else { BAD };
    match part.each().next() {
        Some(Part::Track(t)) => come(new.track(*t).is_ok()),
        Some(Part::Pattern(q)) => come(new.pattern(*q).is_ok()),
        Some(Part::Side(t, Side::Effect(e))) => come(new.track(*t).is_ok_and(|k| k.effects.iter().any(|x| x.id == *e))),
        Some(Part::Side(t, Side::Mute)) => if new.track(*t).is_ok_and(|k| k.mute) { WARM } else { GOOD },
        _ => th().accent,
    }
}

fn many(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") }
}

impl App {
    /// What assistants offer for a song, and what is on.
    pub fn table(&mut self, s: &Shown) -> Arc<Table> {
        let stamp = self.studio.proposals_stamp(s.id);
        if let Some((id, n, t)) = &self.ideas.table && (*id, *n) == (s.id, stamp) { return t.clone() }
        let t = Arc::new(self.studio.table(s.id));
        self.ideas.table = Some((s.id, self.studio.proposals_stamp(s.id), t.clone()));
        t
    }
    /// How the song looks with what is on, if anything is.
    pub fn sketch(&mut self, s: &Shown) -> Option<Arc<Sketch>> {
        // This is the song with all of it already.
        if s.idea.is_some() { return None }
        let t = self.table(s);
        let song = t.song.as_ref()?;
        if let Some((p, k)) = &self.ideas.sketch && Arc::ptr_eq(p, &s.p) && Arc::ptr_eq(&k.song, song) { return Some(k.clone()) }
        let k = Arc::new(Sketch::new(song, &s.p));
        self.ideas.sketch = Some((s.p.clone(), k.clone()));
        Some(k)
    }
    /// Opens the panel when something new is offered, and closes it once all is decided.
    pub fn ideas_come_and_go(&mut self, s: &Shown) {
        let t = self.table(s);
        let new = t.offers.iter().filter(|o| self.ideas.told.insert(o.idea.id)).count();
        if new > 0 {
            self.ideas.open.insert(s.id);
            let ctx = self.ctx.clone();
            self.layout.reveal(&ctx, Tab::Ideas);
        }
        if t.offers.is_empty() && self.ideas.open.remove(&s.id) {
            self.ideas.drafts.retain(|k, _| k.0 != s.id);
            self.layout.hide(Tab::Ideas);
        }
    }

    pub fn turn(&mut self, s: &Shown, idea: SongId, parts: &[Part], on: bool) {
        if let Err(e) = self.studio.switch(s.id, idea, parts, on) { self.toast(e.0, true) }
    }
    pub fn turn_all(&mut self, s: &Shown, on: bool) {
        if let Err(e) = self.studio.switch_all(s.id, on) { self.toast(e.0, true) }
    }
    /// Mutes a track, or lets it be heard. One that is only muted on trial loses that change.
    pub fn mute(&mut self, s: &Shown, track: Id) {
        let t = self.table(s);
        if self.only_proposed(s, track) { return self.listen_only(s, track, false) }
        let own = t.offers.iter().find_map(|o| o.idea.changes.iter().zip(&o.lit).find(|(c, l)| **l == Lit::On && c.part == Part::Side(track, Side::Mute)).map(|(c, _)| (o.idea.id, c.part.clone())));
        match own {
            Some((idea, part)) => self.turn(s, idea, &[part], false),
            None => { self.edit(s, "Mute a track", |p| { let x = p.track_mut(track)?; x.mute = !x.mute; Ok(()) }); }
        }
    }
    /// Hears a track alone, or all of them again.
    pub fn solo(&mut self, s: &Shown, track: Id) {
        if self.only_proposed(s, track) { return self.listen_only(s, track, true) }
        self.edit(s, "Solo a track", |p| { let x = p.track_mut(track)?; x.solo = !x.solo; Ok(()) });
    }
    /// Is this track not in the song itself?
    fn only_proposed(&self, s: &Shown, track: Id) -> bool {
        self.studio.song(s.id).is_ok_and(|x| x.project().track(track).is_err())
    }
    fn listen_only(&mut self, s: &Shown, track: Id, solo: bool) {
        if let Err(e) = self.studio.trial_track(s.id, track, solo) { self.toast(e.0, true) }
    }
    /// Goes to a proposed clip: its notes, or the recording.
    pub fn open_offered(&mut self, s: &Shown, c: &Clip) {
        self.choose(s, c.track);
        let v = self.view(s);
        v.clips.clear();
        match c.pattern() {
            Some(q) => (v.pattern, v.tab, v.roll.fitted) = (Some(q), Some(Tab::Roll), false),
            None => (v.piece, v.tab) = (Some(c.id), Some(Tab::Sound)),
        }
    }
    /// The song as the sound editor sees it.
    pub fn in_nodes(&mut self, s: &Shown) -> Shown {
        let (track, effect) = (self.view(s).track, self.nodes.effect);
        let there = self.on(s, track);
        if there.idea.is_some() { return there }
        let on = |p: &Project| effect.filter(|e| p.track(track).is_ok_and(|t| t.effects.iter().any(|x| x.id == *e)));
        if let Some(e) = on(&s.p) { return self.side(s, track, Side::Effect(e)) }
        if let Some(e) = self.sketch(s).and_then(|k| on(&k.song)) { return self.on(s, e) }
        self.side(s, track, Side::Sound)
    }
    fn comments(&self, s: &Shown, t: &Table) -> Vec<(Option<SongId>, String)> {
        t.offers.iter().map(|o| Some(o.idea.id)).chain([None]).filter_map(|i| Some((i, self.ideas.drafts.get(&(s.id, i))?.trim().to_owned()))).filter(|c| !c.1.is_empty()).collect()
    }
}

/// Says, above what is only proposed, where changes to it go. Gives the room that is left.
/// `what` names it when the rest of the track is in the song.
pub fn above(ui: &Ui, r: Rect, s: &Shown, what: &str) -> Rect {
    if s.idea.is_none() { return r }
    let (line, rest) = r.split_top_bottom_at_y(r.top() + 22.0);
    let p = ui.painter();
    p.rect_filled(line, 0.0, mix(GOOD, th().bg, 0.84));
    dot(p, line.left_center() + vec2(16.0, 0.0), 3.5, GOOD);
    let text = match (what, line.width() > 620.0) {
        ("", true) => "Only proposed. What you change here changes the idea, and your song stays as it is until you keep it".into(),
        ("", false) => "Only proposed. Changes go into the idea".into(),
        (x, true) => format!("{x} is only proposed. Changes to it go into the idea. Disable it to see the one in your song"),
        (x, false) => format!("{x} is only proposed. Changes go into the idea"),
    };
    label(p, text, line.left_center() + vec2(28.0, 0.0), Align2::LEFT_CENTER, 11.5, false, th().text, line.width() - 36.0);
    rest
}

/// The line over the song: whether it is heard as it is, and the way back and forth.
pub fn line(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let t = app.table(s);
    let c = th();
    let on = t.on > 0;
    ui.painter().rect_filled(r, 0.0, if on { mix(GOOD, c.bg, 0.86) } else { lift(c.panel, 3) });
    ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, lift(c.bg, -8)));
    let mut ui = ui.new_child(UiBuilder::new().max_rect(r.shrink2(vec2(12.0, 3.0))).id_salt("on trial").layout(Layout::left_to_right(Align::Center)));
    ui.spacing_mut().item_spacing.x = 10.0;
    dot(ui.painter(), ui.available_rect_before_wrap().left_center() + vec2(5.0, 0.0), 3.5, if on { GOOD } else { c.faint });
    ui.add_space(14.0);
    ui.label(RichText::new(if on { format!("You hear your song with {} enabled", many(t.on, "change")) } else { "You hear your song as it is".into() }).size(12.5));
    if on {
        if ui.button("Disable all").on_hover_text("Hear your song as it is, to compare").clicked() { app.turn_all(s, false) }
    } else if t.before > 0 && ui.button("Enable them again").on_hover_text(format!("The {} from before", many(t.before, "change"))).clicked() { app.turn_all(s, true) }
    if !app.places.contains_key(&Tab::Ideas) && ui.button("Show the ideas").clicked() { app.view(s).tab = Some(Tab::Ideas) }
}

/// A switch with the text beside it. Says whether the switch, and whether the text was clicked.
fn row(ui: &mut Ui, id: impl AsIdSalt, text: &str, lit: Lit, c: Color32) -> (bool, bool) {
    let t = th();
    let wide = ui.available_width();
    let on = lit != Lit::Off;
    let g = ui.painter().layout(text.to_owned(), FontId::proportional(13.2), if on { t.text } else { mix(t.text, t.dim, 0.5) }, wide - 44.0);
    let (r, _) = ui.allocate_exact_size(vec2(wide, g.size().y.max(18.0) + 6.0), Sense::hover());
    let id = ui.scope_id().with(id);
    let knob = Rect::from_min_size(pos2(r.left(), r.center().y - 8.0), vec2(30.0, 16.0));
    let a = ui.interact(knob.expand2(vec2(3.0, 4.0)), id.with("switch"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text(if on { "Disable" } else { "Enable" });
    let b = ui.interact(Rect::from_min_max(pos2(knob.right() + 4.0, r.top()), r.max), id.with("text"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).on_hover_text("Show where this is");
    if b.hovered() { flat(ui.painter(), Rect::from_min_max(pos2(knob.right() + 4.0, r.top()), r.max), 4.0, lift(t.raised, 9)) }
    let at = ui.ctx().animate_bool(id, on);
    let back = mix(c, lift(t.raised, 26), 1.0 - at);
    flat(ui.painter(), knob, 8.0, if a.hovered() { lift(back, 14) } else { back });
    let some = matches!(lit, Lit::Some(..));
    dot(ui.painter(), pos2(knob.left() + 8.0 + 14.0 * if some { 0.5 } else { at }, knob.center().y), 5.5, if on { t.bg } else { t.dim });
    ui.painter().galley(pos2(knob.right() + 10.0, r.center().y - g.size().y / 2.0), g, t.text);
    (a.clicked(), b.clicked())
}

fn place(app: &mut App, s: &Shown, c: &Change) {
    let there: Vec<Id> = c.track.into_iter().filter(|t| app.on(s, *t).p.track(*t).is_ok()).collect();
    match c.beats {
        Some((from, to)) => crate::comments::go(app, s, &Spot { tracks: there, pattern: None, from, to, keys: None }),
        None => if let Some(t) = there.first() { app.choose(s, *t); app.view(s).tab = Some(Tab::Playlist) },
    }
}

fn hint(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).size(12.0).color(th().dim)).wrap());
}

fn said(ui: &mut Ui, t: &Table, about: Option<SongId>) {
    // What was said about an idea that is gone stands with the rest.
    let there = |i: SongId| t.offers.iter().any(|o| o.idea.id == i);
    for l in t.talk.iter().filter(|l| l.idea.filter(|i| there(*i)) == about) {
        let (who, c) = match &l.by { Author::User => ("You".to_owned(), th().accent), a => (a.to_string(), GOOD) };
        let mut job = text::LayoutJob::default();
        job.append(&format!("{who}: "), 0.0, TextFormat { font_id: FontId::new(12.5, bold()), color: c, ..Default::default() });
        job.append(&l.text, 0.0, TextFormat { font_id: FontId::proportional(12.5), color: th().text, ..Default::default() });
        ui.add(Label::new(job).wrap());
    }
}

pub fn show(app: &mut App, ui: &mut Ui, r: Rect, s: &Shown) {
    let c = th();
    ui.painter().rect_filled(r, 0.0, c.panel);
    let t = app.table(s);
    let known = ui.scope_id().with("height of the decision");
    let low = if t.offers.is_empty() { 0.0 } else { ui.data(|d| d.get_temp::<f32>(known)).unwrap_or(230.0).min(r.height() * 0.6) };
    let (upper, lower) = r.split_top_bottom_at_y(r.bottom() - low);
    let mut inner = ui.new_child(UiBuilder::new().max_rect(upper.shrink2(vec2(12.0, 6.0))).id_salt("ideas"));
    inner.set_clip_rect(upper.intersect(ui.clip_rect()));
    ScrollArea::vertical().auto_shrink(false).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
        if t.offers.is_empty() {
            hint(ui, "Ask your assistant for ideas: \"Give me three ideas for a bass here\". They appear here, and you try each change in your song before anything is kept.");
        }
        let waiting = app.studio.together.waiting();
        for by in t.authors() {
            ui.horizontal(|ui| {
                ui.label(RichText::new(by.to_string()).family(bold()).color(GOOD));
                if waiting.contains(&(by.clone(), s.id)) { ui.label(RichText::new("waits for you").size(11.5).color(WARM)); }
            });
            let mine: Vec<&Offer> = t.offers.iter().filter(|o| o.idea.by == by).collect();
            let mut asked: Vec<&str> = vec![];
            for o in &mine { if !o.idea.about.is_empty() && !asked.contains(&o.idea.about.as_str()) { asked.push(&o.idea.about) } }
            // The newest question is the one to answer.
            if let Some(q) = asked.last() { ui.add(Label::new(RichText::new(*q).size(14.5).family(bold())).wrap()); }
            if t.authors().first() == Some(&by) { hint(ui, "Enable changes to try them in your song. Nothing is final until you finish at the bottom."); said(ui, &t, None) }
            for o in mine { card(app, ui, s, &t, o) }
        }
        for a in &t.busy { hint(ui, &format!("{a} is preparing ideas.")) }
        ui.add_space(6.0);
        let mut ask = s.p.ask;
        if ui.checkbox(&mut ask, "Assistants ask me first").on_hover_text("They do not change this song by themselves. Whatever they do comes here, for you to try and to decide").changed() {
            app.edit(s, "Choose whether assistants ask first", |p| { p.ask = ask; Ok(()) });
        }
        ui.add_space(10.0);
    });
    if t.offers.is_empty() { return }
    ui.painter().rect_filled(lower, 0.0, lift(c.panel, 5));
    ui.painter().hline(lower.x_range(), lower.top(), Stroke::new(1.0, c.line));
    let mut inner = ui.new_child(UiBuilder::new().max_rect(lower.shrink2(vec2(12.0, 9.0))).id_salt("decision"));
    inner.set_clip_rect(lower.intersect(ui.clip_rect()));
    let high = ScrollArea::vertical().auto_shrink([false, true]).show(&mut inner, |ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 5.0);
        decide(app, ui, s, &t);
        ui.min_rect().height()
    }).inner + 20.0;
    if (high - low).abs() > 0.5 { ui.data_mut(|d| d.insert_temp(known, high)); ui.ctx().request_repaint() }
}

fn card(app: &mut App, ui: &mut Ui, s: &Shown, t: &Table, o: &Offer) {
    let c = th();
    let i = &o.idea;
    let (on, all) = (o.on(), o.lit.len());
    let whole = o.lit.iter().all(|l| *l == Lit::On);
    Frame::new().fill(c.raised).stroke(Stroke::new(1.0, if on > 0 { mix(GOOD, c.bg, 0.45) } else { c.line })).corner_radius(8).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let folded = app.ideas.folded.contains(&i.id);
        ui.horizontal(|ui| {
            let (r, x) = ui.allocate_exact_size(vec2(14.0, 18.0), Sense::click());
            let m = r.center();
            let ink = if x.hovered() { c.text } else { c.dim };
            if folded { triangle(ui.painter(), [m + vec2(-3.0, -5.0), m + vec2(4.0, 0.0), m + vec2(-3.0, 5.0)], ink) } else { triangle(ui.painter(), [m + vec2(-5.0, -3.0), m + vec2(5.0, -3.0), m + vec2(0.0, 4.0)], ink) }
            let text = if on == 0 { "Enable all" } else if whole { "Disable all" } else { "Enable the rest" };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let b = Button::new(RichText::new(text).size(12.0).color(if whole { c.text } else { c.on_accent })).fill(if whole { lift(c.raised, 14) } else { c.accent });
                if ui.add(b).on_hover_text(if whole { "Your song without this idea" } else { "Hear your song with all of this idea" }).clicked() { app.turn(s, i.id, &o.parts(), !whole) }
                if folded { ui.label(RichText::new(if on == 0 { many(all, "change") } else { format!("{on} of {all}") }).size(11.5).color(if on > 0 { GOOD } else { c.faint })); }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let name = ui.add(Label::new(RichText::new(if i.name.is_empty() { "Changes" } else { &i.name }).size(13.5).family(bold())).truncate().sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand);
                    if x.clicked() || name.clicked() { if folded { app.ideas.folded.remove(&i.id); } else { app.ideas.folded.insert(i.id); } }
                });
            });
        });
        if folded { return }
        if !i.text.is_empty() { hint(ui, &i.text) }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for (n, (x, lit)) in i.changes.iter().zip(&o.lit).enumerate() {
                let text = match lit { Lit::Some(a, b) => format!("{} ({a} of {b} enabled)", x.text), _ => x.text.clone() };
                let (switch, look) = row(ui, (i.id, n), &text, *lit, tint(&x.part, &i.song));
                if switch { app.turn(s, i.id, std::slice::from_ref(&x.part), *lit == Lit::Off) }
                if look { place(app, s, x) }
            }
        });
        said(ui, t, Some(i.id));
        let key = (s.id, Some(i.id));
        if app.ideas.drafts.contains_key(&key) {
            let fresh = app.ideas.fresh == Some(i.id);
            let Some(text) = app.ideas.drafts.get_mut(&key) else { return };
            let e = ui.add(TextEdit::multiline(text).hint_text("What do you think of it?").desired_rows(2).desired_width(f32::INFINITY));
            let empty = text.trim().is_empty();
            if fresh { e.request_focus(); app.ideas.fresh = None }
            if e.lost_focus() && empty { app.ideas.drafts.remove(&key); } else if !empty { ui.label(RichText::new("Not sent yet. It goes along when you finish at the bottom.").size(11.0).color(c.faint)); }
        } else if ui.add(Label::new(RichText::new("Comment on this idea").size(12.0).color(c.accent)).sense(Sense::click())).on_hover_cursor(CursorIcon::PointingHand).clicked() {
            app.ideas.drafts.insert(key, String::new());
            app.ideas.fresh = Some(i.id);
        }
    });
}

/// The end of the panel: a comment on everything, and the two ways to go on.
fn decide(app: &mut App, ui: &mut Ui, s: &Shown, t: &Table) {
    let c = th();
    if !t.note.is_empty() { ui.add(Label::new(RichText::new(&t.note).size(12.0).color(WARM)).wrap()); }
    let waiting = app.studio.together.waiting();
    for (by, read) in app.studio.asked(s.id) {
        if read || waiting.contains(&(by.clone(), s.id)) { hint(ui, &format!("{by} works on it. New ideas appear here. Meanwhile you can go on listening and switching.")) } else {
            ui.add(Label::new(RichText::new(format!("{by} does not wait for you any more. Write to it in its own window, for example \"go on\": it finds your comments then.")).size(12.0).color(WARM)).wrap());
        }
    }
    ui.label(RichText::new("Comment on all of it").size(12.5).family(bold()));
    let text = app.ideas.drafts.entry((s.id, None)).or_default();
    ui.add(TextEdit::multiline(text).hint_text("Not convinced yet? Say what is missing").desired_rows(2).desired_width(f32::INFINITY));
    let comments = app.comments(s, t);
    let n = comments.len();
    let wide = |text: String, main: bool| Button::new(RichText::new(text).family(bold()).color(if main { c.on_accent } else { c.text })).fill(if main { c.accent } else { lift(c.raised, 14) }).truncate();
    let size = vec2(ui.available_width(), 28.0);
    ui.add_space(2.0);
    if ui.add_sized(size, wide(if n == 0 { "Ask for more ideas".into() } else { format!("Send {}", many(n, "comment")) }, false)).clicked() {
        match app.studio.send_comments(s.id, &comments) {
            Ok(()) => app.ideas.drafts.retain(|k, _| k.0 != s.id),
            Err(e) => app.toast(e.0, true),
        }
    }
    ui.label(RichText::new("Not convinced yet. Nothing is kept, and all ideas stay here.").size(11.0).color(c.dim));
    ui.add_space(3.0);
    if ui.add_sized(size, wide(if t.on == 0 { "Keep my song as it is".into() } else { format!("Keep {}", many(t.on, "change")) }, true)).clicked() {
        match app.studio.keep_changes(s.id, &comments) {
            Ok(()) => {
                app.ideas.drafts.retain(|k, _| k.0 != s.id);
                app.toast(if t.on == 0 { "Your song stays as it was".into() } else { format!("{} in your song now. Ctrl+Z takes them back", if t.on == 1 { "1 change is".into() } else { format!("{} changes are", t.on) }) }, false);
            }
            Err(e) => app.toast(e.0, true),
        }
    }
    let rest = match t.off { 0 => String::new(), 1 => "The disabled one is dismissed.".into(), n => format!("The {n} disabled ones are dismissed.") };
    let too = if n > 0 { " Your comments go along." } else { "" };
    ui.label(RichText::new(if t.on == 0 { format!("All ideas are dismissed.{too}") } else { format!("What is enabled goes into your song. {rest}{too}") }).size(11.0).color(c.dim));
}

/// The ideas that change a pattern of the song: how much of it is on, and which notes come and go in all.
pub struct Within {
    pub idea: SongId,
    pub name: String,
    pub part: Part,
    pub lit: Lit,
    pub new: Vec<Note>,
    pub gone: Vec<Note>,
}

pub fn within(t: &Table, p: &Project, pattern: Id) -> Vec<Within> {
    t.offers.iter().filter_map(|o| {
        let (c, lit) = o.idea.changes.iter().zip(&o.lit).find(|(c, _)| c.part == Part::Pattern(pattern))?;
        let (new, gone) = note_changes(&p.pattern(pattern).ok()?.notes, &o.idea.song.pattern(pattern).ok()?.notes);
        Some(Within { idea: o.idea.id, name: if o.idea.name.is_empty() { o.idea.by.to_string() } else { o.idea.name.clone() }, part: c.part.clone(), lit: *lit, new, gone })
    }).collect()
}

impl Within {
    /// One note of it: it comes, and what it replaces goes; or it goes for good.
    pub fn single(&self, pattern: Id, new: Option<Note>, gone: Option<Note>) -> Part {
        let old = new.as_ref().and_then(|n| replaced(n, &self.gone)).or(gone);
        Part::Notes { pattern, gone: old.into_iter().collect(), new: new.into_iter().collect() }
    }
    /// Notes that go without another in their place.
    pub fn only_gone(&self) -> Vec<Note> {
        let taken: Vec<Note> = self.new.iter().filter_map(|n| replaced(n, &self.gone)).collect();
        self.gone.iter().filter(|n| !taken.contains(n)).copied().collect()
    }
}

/// Small coloured words at the right of a track's head, as many as fit. Gives where they begin.
pub fn tags(p: &Painter, right: Pos2, room: f32, l: &[(String, Color32)]) -> f32 {
    let mut x = right.x;
    for (n, (text, c)) in l.iter().enumerate() {
        let left = l.len() - n;
        let g = p.layout_no_wrap(text.clone(), FontId::new(10.5, bold()), th().bg);
        let more = if left > 1 { 22.0 } else { 0.0 };
        if right.x - x + g.size().x + 10.0 + more > room {
            let g = p.layout_no_wrap(format!("+{left}"), FontId::new(10.5, bold()), *c);
            if right.x - x + g.size().x > room { break }
            x -= g.size().x;
            p.galley(pos2(x, right.y - g.size().y / 2.0), g, *c);
            break;
        }
        let r = Rect::from_min_max(pos2(x - g.size().x - 8.0, right.y - 8.0), pos2(x, right.y + 8.0));
        flat(p, r, 4.0, *c);
        p.galley(r.center() - g.size() / 2.0, g, th().bg);
        x = r.left() - 4.0;
    }
    x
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
