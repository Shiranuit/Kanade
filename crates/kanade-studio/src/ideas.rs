//! Ideas on trial: single changes of what assistants offer are switched on and off in the song, heard and seen there, and
//! kept or talked about at the end. Until they are kept, the song itself does not know them.

use std::fmt::Write;
use std::sync::Arc;

use kanade_core::{Author, Error, Id, Note, Part, Project, Result, Side, SongId, clash, fail, note_changes};

use crate::drafts::Proposal;
use crate::live::{Heard, TRIAL};
use crate::{Studio, lock};

/// Something said about the ideas for a song.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// About this one, or about all of them.
    pub idea: Option<SongId>,
    pub by: Author,
    pub text: String,
}

/// A change that is switched on, and the idea it comes from.
#[derive(Debug, Clone, PartialEq)]
struct On {
    draft: SongId,
    part: Part,
}

/// What is tried in one song.
pub(crate) struct Trial {
    song: SongId,
    on: Vec<On>,
    /// What was on before all was switched off.
    before: Vec<On>,
    /// What the user should know about the last switch.
    note: String,
    /// Tracks the song does not have yet, heard alone or not at all.
    solo: Vec<Id>,
    mute: Vec<Id>,
    talk: Vec<Line>,
    /// Who was asked for more and has not come back since.
    asked: Vec<Author>,
    /// Counts what happens here.
    stamp: u64,
}

/// Is a change switched on?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lit {
    Off,
    On,
    /// Only so many of its notes.
    Some(usize, usize),
}

/// An idea with its switches.
#[derive(Debug, Clone)]
pub struct Offer {
    pub idea: Proposal,
    pub lit: Vec<Lit>,
}

/// Everything there is to choose from for a song.
#[derive(Debug, Clone, Default)]
pub struct Table {
    pub offers: Vec<Offer>,
    pub talk: Vec<Line>,
    pub note: String,
    /// How many changes are on, how many are off, and how many can be switched on again together.
    pub on: usize,
    pub off: usize,
    pub before: usize,
    pub solo: Vec<Id>,
    pub mute: Vec<Id>,
    /// The song with what is on, if anything is.
    pub song: Option<Arc<Project>>,
    /// Who has begun ideas that are not offered yet.
    pub busy: Vec<Author>,
    /// What is on, and from which idea.
    from: Vec<(SongId, Part)>,
}

/// Comments to send: on one idea, or on all of it.
pub type Comments = [(Option<SongId>, String)];

impl Offer {
    pub fn parts(&self) -> Vec<Part> {
        self.idea.changes.iter().map(|c| c.part.clone()).collect()
    }
    pub fn on(&self) -> usize {
        self.lit.iter().filter(|l| **l != Lit::Off).count()
    }
}

/// What becomes of the notes of a pattern that both songs have.
fn turned(base: &Project, new: &Project, pattern: Id) -> Option<(Vec<Note>, Vec<Note>)> {
    Some(note_changes(&base.pattern(pattern).ok()?.notes, &new.pattern(pattern).ok()?.notes))
}

/// Is one change the same in two ideas, as when the second began as a copy of the first?
fn same(base: &Project, a: (&Project, &Part), b: (&Project, &Part)) -> bool {
    a.1.same_place(b.1) && !clash(base, a, b)
}

fn quoted(name: &str) -> String {
    if name.is_empty() { "your proposal".into() } else { format!("\"{name}\"") }
}

impl Studio {
    fn trial<T>(&self, song: SongId, f: impl FnOnce(&mut Trial) -> T) -> T {
        let mut all = lock(&self.trials);
        let i = all.iter().position(|t| t.song == song).unwrap_or_else(|| {
            all.push(Trial { song, on: vec![], before: vec![], note: String::new(), solo: vec![], mute: vec![], talk: vec![], asked: vec![], stamp: 0 });
            all.len() - 1
        });
        f(&mut all[i])
    }
    pub(crate) fn trial_stamp(&self, song: SongId) -> u64 {
        lock(&self.trials).iter().find(|t| t.song == song).map_or(0, |t| t.stamp)
    }
    pub(crate) fn forget_trial(&self, song: SongId) {
        lock(&self.trials).retain(|t| t.song != song);
    }

    /// What there is to choose from now, and what is on. What an assistant has withdrawn, or changed since, is switched off.
    pub fn table(&self, song: SongId) -> Table {
        let Ok(it) = self.workspace.song(song) else { return Table::default() };
        let all = self.proposals(song);
        let base = it.project();
        let (changed, by_hand) = self.reworked(song);
        let (ideas, rest): (Vec<Proposal>, Vec<Proposal>) = all.into_iter().partition(|p| p.ready && !p.changes.is_empty());
        let mut busy: Vec<Author> = vec![];
        for p in rest { if !busy.contains(&p.by) { busy.push(p.by) } }
        if ideas.is_empty() && lock(&self.trials).iter().all(|t| t.song != song) { return Table { busy, ..Table::default() } }
        let find = |id: SongId| ideas.iter().find(|i| i.id == id);
        let (table, moved) = self.trial(song, |t| {
            let old = t.on.clone();
            let mut notes = vec![];
            let mut still = |o: &On| -> Option<On> {
                let i = find(o.draft)?;
                let c = i.changes.iter().find(|c| c.part.same_place(&o.part))?;
                if let Some(was) = changed.iter().find(|x| x.0 == o.draft).map(|x| &x.1) && clash(&base, (was, &o.part), (&i.song, &c.part)) {
                    notes.push(format!("{} was changed by {}, so it is disabled. Enable it to hear how it is now.", c.text, i.by));
                    return None;
                }
                let Part::Notes { pattern, gone, new } = &o.part else { return Some(On { draft: o.draft, part: c.part.clone() }) };
                let (come, go) = turned(&base, &i.song, *pattern)?;
                let (gone, new): (Vec<Note>, Vec<Note>) = (gone.iter().filter(|n| go.contains(n)).copied().collect(), new.iter().filter(|n| come.contains(n)).copied().collect());
                (!gone.is_empty() || !new.is_empty()).then(|| On { draft: o.draft, part: Part::Notes { pattern: *pattern, gone, new } })
            };
            t.on = t.on.iter().filter_map(&mut still).collect();
            t.before = t.before.iter().filter_map(&mut still).collect();
            if !notes.is_empty() { t.note = notes.join(" ") }
            let mut p = (*base).clone();
            t.on.retain(|o| {
                let Some(i) = find(o.draft) else { return false };
                let mut q = p.clone();
                match q.take_over(&base, &i.song, &o.part) { Ok(()) => { p = q; true } Err(e) => { t.note = format!("{} It is disabled.", e.0); false } }
            });
            let coming = |p: &Project, l: &mut Vec<Id>| l.retain(|x| p.track(*x).is_ok() && base.track(*x).is_err());
            // A switch on a proposed track is only for listening, so it stays with the trial.
            if !t.on.is_empty() { coming(&p, &mut t.solo); coming(&p, &mut t.mute) }
            for x in &mut p.tracks { x.solo |= t.solo.contains(&x.id); x.mute |= t.mute.contains(&x.id) }
            let lit = |i: &Proposal, part: &Part| {
                let Some(o) = t.on.iter().find(|o| o.draft == i.id && o.part.same_place(part) || find(o.draft).is_some_and(|x| same(&base, (&x.song, &o.part), (&i.song, part)))) else { return Lit::Off };
                let Part::Notes { pattern, gone, new } = &o.part else { return Lit::On };
                turned(&base, &i.song, *pattern).map_or(Lit::On, |(a, b)| Lit::Some(gone.len() + new.len(), a.len() + b.len()))
            };
            let offers: Vec<Offer> = ideas.iter().map(|i| Offer { lit: i.changes.iter().map(|c| lit(i, &c.part)).collect(), idea: i.clone() }).collect();
            let moved = old != t.on || by_hand;
            if moved { t.stamp += 1 }
            let off = offers.iter().flat_map(|o| &o.lit).filter(|l| **l == Lit::Off).count();
            (Table { off, on: t.on.len(), before: t.before.len(), talk: t.talk.clone(), note: t.note.clone(), solo: t.solo.clone(), mute: t.mute.clone(), song: (!t.on.is_empty()).then(|| Arc::new(p)), from: t.on.iter().map(|o| (o.draft, o.part.clone())).collect(), offers, busy }, moved)
        });
        if moved { self.play_table(song, &table, base) }
        table
    }

    fn play_table(&self, song: SongId, t: &Table, base: Arc<Project>) {
        match &t.song {
            Some(p) => if let Ok(l) = self.live(song) { l.hear(Some(Heard { id: TRIAL, song: p.clone(), base: Some(base) })) },
            None => if let Some(l) = self.running(song) { l.hear(None) },
        }
    }
    /// The song with what is on trial, if anything is.
    pub fn as_heard(&self, song: SongId) -> Result<Arc<Project>> {
        let base = self.workspace.song(song)?.project();
        Ok(self.table(song).song.unwrap_or(base))
    }
    /// Lets the song be heard as it is on trial, or as it is.
    pub(crate) fn hear_trial(&self, song: SongId) -> Result<()> {
        let base = self.workspace.song(song)?.project();
        let t = self.table(song);
        self.play_table(song, &t, base);
        Ok(())
    }

    /// Switches changes of an idea on or off. Whatever cannot be had together with them goes off, and `Table::note` says so.
    pub fn switch(&self, song: SongId, idea: SongId, parts: &[Part], on: bool) -> Result<()> {
        let base = self.workspace.song(song)?.project();
        let table = self.table(song);
        let find = |id: SongId| table.offers.iter().map(|o| &o.idea).find(|i| i.id == id);
        let i = find(idea).ok_or_else(|| Error("This idea is not offered any more".into()))?;
        self.trial(song, |t| {
            let mut lost = vec![];
            for part in parts {
                let whole = i.changes.iter().find(|c| c.part.same_place(part)).map(|c| c.part.clone()).ok_or_else(|| Error("This change is not in the idea any more".into()))?;
                let is = |o: &On| o.draft == idea && o.part.same_place(part) || find(o.draft).is_some_and(|x| same(&base, (&x.song, &o.part), (&i.song, part)));
                // Of single notes, those that are on already count too.
                let wanted = match part {
                    Part::Notes { pattern, gone, new } => {
                        let all = turned(&base, &i.song, *pattern).ok_or_else(|| Error("These notes are not in the song".into()))?;
                        let (mut come, mut go) = match t.on.iter().find(|o| is(o)).map(|o| &o.part) { None => (vec![], vec![]), Some(Part::Notes { gone, new, .. }) => (new.clone(), gone.clone()), Some(_) => all.clone() };
                        for (l, with) in [(&mut come, new), (&mut go, gone)] {
                            l.retain(|n| !with.contains(n));
                            if on { l.extend(with) }
                        }
                        if come.is_empty() && go.is_empty() { None } else if (come.len(), go.len()) == (all.0.len(), all.1.len()) { Some(whole) } else { Some(Part::Notes { pattern: *pattern, gone: go, new: come }) }
                    }
                    _ => on.then_some(whole),
                };
                t.on.retain(|o| !is(o));
                let Some(part) = wanted else { continue };
                t.on.retain(|o| {
                    let Some(x) = find(o.draft).filter(|x| x.id != idea) else { return true };
                    if !clash(&base, (&x.song, &o.part), (&i.song, &part)) { return true }
                    let text = x.changes.iter().find(|c| c.part.same_place(&o.part)).map_or("A change", |c| c.text.as_str());
                    lost.push(if x.name.is_empty() { text.to_owned() } else { format!("{text} (\"{}\")", x.name) });
                    false
                });
                t.on.push(On { draft: idea, part });
            }
            t.note = match &lost[..] {
                [] => String::new(),
                [one] => format!("{one} is disabled now, because of a clash with what you just enabled."),
                l => format!("{} are disabled now, because of a clash with what you just enabled.", l.join(", ")),
            };
            t.before.clear();
            t.stamp += 1;
            Ok::<_, Error>(())
        })?;
        self.hear_trial(song)
    }
    /// Switches everything off, and remembers it, or switches the same on again.
    pub fn switch_all(&self, song: SongId, on: bool) -> Result<()> {
        self.trial(song, |t| {
            if on && !t.before.is_empty() { t.on = std::mem::take(&mut t.before) } else if !on && !t.on.is_empty() { t.before = std::mem::take(&mut t.on) }
            t.note.clear();
            t.stamp += 1;
        });
        self.hear_trial(song)
    }
    /// Hears a proposed track alone, or not at all. For tracks of the song itself, their own switches do that.
    pub fn trial_track(&self, song: SongId, track: Id, solo: bool) -> Result<()> {
        self.trial(song, |t| {
            let l = if solo { &mut t.solo } else { &mut t.mute };
            match l.iter().position(|x| *x == track) { Some(i) => drop(l.remove(i)), None => l.push(track) }
            t.stamp += 1;
        });
        self.hear_trial(song)
    }

    /// The user changes something that is only proposed: the idea changes, and the song stays as it is. With a `gesture`,
    /// a run of these is one step.
    pub fn edit_idea<T>(&self, song: SongId, idea: SongId, gesture: Option<&str>, label: &str, change: impl FnOnce(&mut Project) -> Result<T>) -> Result<T> {
        let it = self.workspace.song(idea)?;
        let of = |t: Table| t.offers.into_iter().find(|o| o.idea.id == idea);
        let old = of(self.table(song)).map_or(vec![], |o| o.parts());
        let made = match gesture { Some(g) => it.lock().drag(Author::User, g, label, change), None => it.lock().edit(Author::User, label, change) }?;
        // What this adds to the idea is meant to be heard too.
        let new: Vec<Part> = of(self.table(song)).map_or(vec![], |o| o.idea.changes.iter().zip(&o.lit).filter(|(c, l)| **l == Lit::Off && !old.iter().any(|p| p.same_place(&c.part))).map(|(c, _)| c.part.clone()).collect());
        if !new.is_empty() { self.switch(song, idea, &new, true)? }
        Ok(made)
    }
    /// Takes back what the user did last to an idea, or does it again. What its assistant did stays.
    pub fn undo_idea(&self, song: SongId, idea: SongId, back: bool) -> Option<String> {
        let it = self.workspace.song(idea).ok()?;
        self.table(song);
        let label = {
            let mut g = it.lock();
            let (steps, at) = g.history();
            let i = if back { Some(at).filter(|i| *i > 0) } else { Some(at + 1) }?;
            if steps.get(i)?.author != Author::User { return None }
            if back { g.undo() } else { g.redo() }
        }?;
        self.seen_now(idea);
        self.trial(song, |t| t.stamp += 1);
        let _ = self.hear_trial(song);
        Some(label)
    }
    /// Brings what was set inside plugins that only play on trial into the ideas they come from.
    pub fn collect_trial(&self, song: SongId) {
        let Some(l) = self.running(song) else { return };
        let list = l.set_on_trial();
        if list.is_empty() { return }
        let Ok(base) = self.workspace.song(song).map(|s| s.project()) else { return };
        for (owner, name, state) in list {
            let Some(idea) = self.table(song).home(&base, owner) else { continue };
            let _ = self.edit_idea(song, idea, Some(&format!("plugin {owner}")), &format!("Change the sound of {name}"), |p| { kanade_core::file::set_plugin_state(p, owner, state); Ok(()) });
        }
    }

    /// The user is not convinced yet: sends comments, or asks for more ideas. Nothing is kept, and everything stays.
    pub fn send_comments(&self, song: SongId, comments: &Comments) -> Result<()> {
        let _ = self.current(song);
        self.collect_trial(song);
        let table = self.table(song);
        if table.offers.is_empty() { return fail("There is no idea to comment on") }
        let comments = spoken(comments);
        for by in table.authors() {
            let mine = comments.iter().filter(|c| c.0.is_none_or(|i| table.by(i) == Some(&by))).cloned().collect::<Vec<_>>();
            if mine.is_empty() && !comments.is_empty() { continue }
            let what = if mine.is_empty() { "would like more ideas".to_owned() } else { format!("is not convinced yet.{}", table.said(&mine)) };
            let what = format!("{what}{}", self.by_hand(&table, &by));
            self.tell_agent(&by, song, format!("{what} Nothing is kept yet, and all your ideas are still there. Offer others beside them: `proposal` with `begin` and a new name, `from` one of them if it should begin there, then `ready` and `wait_for_user`. To answer in words, use `say`"), "");
            self.trial(song, |t| if !t.asked.contains(&by) { t.asked.push(by) });
        }
        self.trial(song, |t| {
            t.talk.extend(comments.into_iter().map(|(idea, text)| Line { idea, by: Author::User, text }));
            t.stamp += 1;
        });
        Ok(())
    }
    /// The user has decided: what is on goes into the song, as one step. The rest is dismissed, and every assistant is told.
    pub fn keep_changes(&self, song: SongId, comments: &Comments) -> Result<()> {
        let _ = self.current(song);
        self.collect_trial(song);
        let table = self.table(song);
        if table.offers.is_empty() { return fail("There is nothing to decide on") }
        let on: Vec<On> = self.trial(song, |t| t.on.clone());
        for o in &table.offers { let _ = self.current(o.idea.id); }
        let base = self.workspace.song(song)?.project();
        let find = |id: SongId| table.offers.iter().map(|o| &o.idea).find(|i| i.id == id);
        if let Some(first) = on.first().and_then(|o| find(o.draft)) {
            let mut names: Vec<&str> = on.iter().filter_map(|o| find(o.draft)).map(|i| if !i.name.is_empty() { &i.name } else if !i.text.is_empty() { &i.text } else { "changes" }).collect();
            names.dedup();
            let songs = on.iter().map(|o| Ok((self.workspace.song(o.draft)?.project(), &o.part))).collect::<Result<Vec<_>>>()?;
            self.edit(song, &first.by, &format!("Keep: {}", names.join(", ").chars().take(80).collect::<String>()), |p| songs.iter().try_for_each(|(new, part)| p.take_over(&base, new, part)))?;
        }
        let comments = spoken(comments);
        for by in table.authors() {
            let (mut kept, mut gone) = (vec![], vec![]);
            for o in table.offers.iter().filter(|o| o.idea.by == by) {
                for (c, l) in o.idea.changes.iter().zip(&o.lit) {
                    let text = match l {
                        Lit::Some(..) => on.iter().find(|x| x.draft == o.idea.id && x.part.same_place(&c.part)).map_or(c.text.clone(), |x| notes_said(&base, &x.part)),
                        _ => c.text.clone(),
                    };
                    let text = if o.idea.name.is_empty() { text } else { format!("{text} (\"{}\")", o.idea.name) };
                    if *l == Lit::Off { gone.push(text) } else { kept.push(text) }
                }
            }
            let mine = comments.iter().filter(|c| c.0.is_none_or(|i| table.by(i) == Some(&by))).cloned().collect::<Vec<_>>();
            let mut t = if kept.is_empty() { "kept the song as it is. All your ideas are dismissed".to_owned() } else { format!("has decided. In the song now: {}. {}", kept.join("; "), if gone.is_empty() { "Nothing was dismissed".into() } else { format!("Dismissed: {}", gone.join("; ")) }) };
            if !kept.is_empty() { t += self.by_hand(&table, &by).trim_end_matches('.') }
            let said = table.said(&mine);
            if !said.is_empty() { let _ = write!(t, ".{}", said.trim_end_matches('.')); }
            self.tell_agent(&by, song, t, "");
        }
        self.forget_trial(song);
        for o in &table.offers { self.end_draft(o.idea.id)? }
        self.hear(song, None)
    }

    /// Tells an assistant which of its ideas the user has changed.
    fn by_hand(&self, t: &Table, by: &Author) -> String {
        let l: Vec<String> = t.offers.iter().filter(|o| o.idea.by == *by && self.changed_by_hand(o.idea.id)).map(|o| quoted(&o.idea.name)).collect();
        if l.is_empty() { String::new() } else { format!(" They changed {} by hand, so read it again before you go on.", l.join(", ")) }
    }

    /// An assistant answers in words, about one of its ideas or all of them.
    pub(crate) fn say(&self, song: SongId, by: &Author, idea: Option<SongId>, text: &str) -> Result<()> {
        if text.trim().is_empty() { return fail("Say something in `text`") }
        if !self.table(song).offers.iter().any(|o| o.idea.by == *by) { return fail("You offer nothing for this song now, so there is nothing to talk about. Use `comment_write`") }
        self.trial(song, |t| {
            t.talk.push(Line { idea, by: by.clone(), text: text.trim().into() });
            t.asked.retain(|a| a != by);
            t.stamp += 1;
        });
        Ok(())
    }
    /// An assistant has come back with more.
    pub(crate) fn came_back(&self, song: SongId, by: &Author) {
        if let Some(t) = lock(&self.trials).iter_mut().find(|t| t.song == song) { t.asked.retain(|a| a != by); t.stamp += 1 }
    }
    /// Who was asked for more and has not come back yet, and whether they know.
    pub fn asked(&self, song: SongId) -> Vec<(Author, bool)> {
        let l = lock(&self.trials).iter().find(|t| t.song == song).map(|t| t.asked.clone()).unwrap_or_default();
        l.into_iter().map(|a| { let read = !self.together.unread(&a, song); (a, read) }).collect()
    }
}

fn spoken(comments: &Comments) -> Vec<(Option<SongId>, String)> {
    comments.iter().map(|(i, t)| (*i, t.trim().to_owned())).filter(|c| !c.1.is_empty()).collect()
}

/// Names single notes, for the assistant.
fn notes_said(base: &Project, part: &Part) -> String {
    let Part::Notes { pattern, gone, new } = part else { return String::new() };
    let of = |l: &[Note]| l.iter().take(12).map(|n| format!("{} at beat {}", kanade_core::theory::note_name(n.pitch, false), (n.start * 1000.0).round() / 1000.0)).collect::<Vec<_>>().join(", ");
    let l: Vec<String> = [(new, "new"), (gone, "gone")].into_iter().filter(|x| !x.0.is_empty()).map(|(l, w)| format!("{w}: {}", of(l))).collect();
    format!("only these notes in {}: {}", base.pattern(*pattern).map_or("?", |q| &q.name), l.join(", "))
}

impl Table {
    /// The idea that something on trial comes from: a track, a pattern, an instrument or an effect that is not in the song,
    /// or not like this.
    pub fn home(&self, base: &Project, id: Id) -> Option<SongId> {
        let kind = |p: &Project| p.effects().find(|e| e.id == id).map(|e| e.kind.clone());
        let source = |p: &Project| p.track(id).ok().map(|t| t.source.clone());
        let is = |p: &Project| p.pattern(id).is_ok() || kind(p) != kind(base) || source(p) != source(base);
        let song = |d: SongId| self.offers.iter().find(|o| o.idea.id == d).map(|o| &*o.idea.song);
        // An idea that began as a copy of another has the same things, but they need not come from it.
        let brings = |part: &Part| part.each().any(|x| matches!(x, Part::Track(i) | Part::Pattern(i) | Part::Side(i, Side::Sound) | Part::Side(_, Side::Effect(i)) if *i == id));
        let within = |(d, part): &&(SongId, Part)| song(*d).is_some_and(|p| part.each().any(|x| matches!(x, Part::Track(t) if p.track(*t).is_ok_and(|t| t.effects.iter().any(|e| e.id == id)))));
        self.from.iter().find(|x| brings(&x.1)).or_else(|| self.from.iter().find(within)).or_else(|| self.from.iter().find(|x| song(x.0).is_some_and(is))).map(|x| x.0)
    }
    pub fn authors(&self) -> Vec<Author> {
        let mut l: Vec<Author> = vec![];
        for o in &self.offers { if !l.contains(&o.idea.by) { l.push(o.idea.by.clone()) } }
        l
    }
    /// The idea whose change to one side of a track is on.
    pub fn changes_side(&self, track: Id, side: Side) -> Option<SongId> {
        self.from.iter().find(|x| x.1.each().any(|p| *p == Part::Side(track, side))).map(|x| x.0)
    }
    fn by(&self, idea: SongId) -> Option<&Author> {
        self.offers.iter().find(|o| o.idea.id == idea).map(|o| &o.idea.by)
    }
    fn said(&self, l: &[(Option<SongId>, String)]) -> String {
        l.iter().map(|(i, t)| {
            let t = t.trim_end_matches('.');
            match i.and_then(|i| self.offers.iter().find(|o| o.idea.id == i)) { Some(o) => format!(" About {} they say: \"{t}\".", quoted(&o.idea.name)), None => format!(" They say: \"{t}\".") }
        }).collect()
    }
    /// All of it in words, with numbers to switch by.
    pub fn words(&self) -> String {
        let mut t = String::new();
        for o in &self.offers {
            let i = &o.idea;
            let _ = writeln!(t, "{} {}{} by {}{}", if i.name.is_empty() { "Proposal" } else { "Idea" }, i.id, if i.name.is_empty() { String::new() } else { format!(" \"{}\"", i.name) }, i.by, if i.text.is_empty() { String::new() } else { format!(": {}", i.text) });
            for (n, (c, l)) in i.changes.iter().zip(&o.lit).enumerate() {
                let _ = writeln!(t, "  {}. {}{}", n + 1, c.text, match l { Lit::Off => String::new(), Lit::On => " (enabled)".into(), Lit::Some(a, b) => format!(" ({a} of {b} notes enabled)") });
            }
            for l in self.talk.iter().filter(|l| l.idea == Some(i.id)) { let _ = writeln!(t, "  {}: {}", l.by, l.text); }
        }
        for l in self.talk.iter().filter(|l| l.idea.is_none_or(|i| self.by(i).is_none())) { let _ = writeln!(t, "About all of it, {}: {}", l.by, l.text); }
        if !self.note.is_empty() { let _ = writeln!(t, "{}", self.note); }
        t
    }
}
