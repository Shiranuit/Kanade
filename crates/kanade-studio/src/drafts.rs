//! Proposals: changes an assistant makes on a copy of a song, for the user to hear and to answer. An assistant can offer
//! several ideas to choose from. And versions side by side.

use std::sync::Arc;

use kanade_core::{Author, Change, Error, Id, MASTER, Part, Project, Result, SongId, Target, differences, fail, note_changes};
use kanade_engine::Request;
use kanade_export as sound;

use crate::live::Heard;
use crate::{Studio, lock};

/// Work of one assistant on one song that waits for an answer.
pub struct Draft {
    /// The copy it works on, and the song it is for.
    pub id: SongId,
    pub of: SongId,
    pub by: Author,
    /// The song as the copy knows it: whatever differs from this is proposed.
    base: Arc<Project>,
    /// The assistant is done with it.
    pub ready: bool,
    pub text: String,
    /// What the assistant calls it, when it is one of several ideas.
    pub name: String,
    /// What the assistant asks about all of its ideas together.
    pub about: String,
    /// How the copy was when the user last saw it, but for what came from the song.
    seen: Arc<Project>,
    /// The user has changed it by hand.
    by_hand: bool,
    /// The connection that works on this one now. Another session of the same assistant is not drawn into it.
    now: Option<u64>,
}

/// A proposal, as it is shown.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub id: SongId,
    pub by: Author,
    pub ready: bool,
    pub text: String,
    pub name: String,
    pub about: String,
    pub changes: Vec<Change>,
    pub song: Arc<Project>,
}

impl Proposal {
    /// What to call it in the window.
    pub fn title(&self) -> &str {
        if self.name.is_empty() { "With the changes" } else { &self.name }
    }
    /// The beat where it first differs from the song.
    pub fn begins(&self) -> Option<f64> {
        self.changes.iter().filter_map(|c| c.beats).map(|b| b.0).min_by(f64::total_cmp)
    }
}

/// Tools that always mean the song itself, never a proposal for it.
pub(crate) const ITSELF: [&str; 12] = ["wait_for_user", "user_focus", "comment_write", "comments_read", "song_save", "song_close", "show", "collection", "collection_export", "proposal", "jobs", "settings"];
/// Tools that change nothing, though they do something.
const HARMLESS: [&str; 8] = ["sound_keep", "extensions", "plugin_window", "export", "midi_export", "playback", "history", "listen"];

/// All of a song louder or quieter.
pub fn louder(p: &Project, db: f64) -> Project {
    let mut p = p.clone();
    if let Ok(m) = p.track_mut(MASTER) { m.gain_db += db as f32 }
    p.automation.iter_mut().filter(|a| a.target == Target::TrackGain { track: MASTER }).flat_map(|a| &mut a.points).for_each(|x| x.1 += db as f32);
    p
}

impl Studio {
    /// The song a tool works on when an assistant names this one: itself, or the assistant's proposal for it.
    pub(crate) fn place_of_work(&self, song: SongId, by: &Author, from: u64, tool: &str, looks: bool) -> SongId {
        let Ok(it) = self.workspace.song(song) else { return song };
        let p = it.project();
        if *by == Author::User || it.of.is_some() || ITSELF.contains(&tool) { return song }
        let known = self.draft_of(song, by, from).filter(|id| p.ask || self.is_idea(*id));
        if let Some(id) = known {
            self.follow(id);
            return id;
        }
        if !p.ask || looks || HARMLESS.contains(&tool) { return song }
        self.new_draft(song, by, from, String::new(), &p, &p)
    }
    /// A copy of the song, or of another idea for it, for an assistant to work on from now on.
    fn new_draft(&self, song: SongId, by: &Author, at: u64, name: String, from: &Project, base: &Arc<Project>) -> SongId {
        let mut copy = from.clone();
        // Numbers for new things that neither the song nor another idea gives out meanwhile.
        let highest = lock(&self.drafts).iter().filter(|d| d.of == song).filter_map(|d| Some(self.workspace.song(d.id).ok()?.project().next_id)).fold(base.next_id, Id::max);
        copy.next_id = highest + 100_000;
        let made = self.workspace.create_draft(copy, song);
        let (id, seen) = (made.id, made.project());
        let mut all = lock(&self.drafts);
        all.iter_mut().filter(|d| d.of == song && d.now == Some(at)).for_each(|d| d.now = None);
        all.push(Draft { id, of: song, by: by.clone(), base: base.clone(), ready: false, text: String::new(), name, about: String::new(), seen, by_hand: false, now: Some(at) });
        id
    }
    /// Begins an idea of this name, or goes back to it: what the assistant does from now on belongs to it. A new one can
    /// begin as a copy of another. Says whether it is new.
    pub(crate) fn idea(&self, song: SongId, by: &Author, at: u64, name: &str, from: Option<&str>) -> Result<bool> {
        let name = name.trim();
        if name.is_empty() { return fail("Give the idea a short name in `idea`") }
        if let Some(id) = self.idea_named(song, by, name) {
            if from.is_some() { return fail(format!("There is an idea \"{name}\" already. Without `from` you go on with it")) }
            for d in lock(&self.drafts).iter_mut().filter(|d| d.of == song) { if d.id == id { d.now = Some(at) } else if d.now == Some(at) { d.now = None } }
            return Ok(false);
        }
        if lock(&self.drafts).iter().filter(|d| d.of == song && d.by == *by && !d.ready).count() >= 8 { return fail("Eight ideas at once are too many to choose from. Withdraw some") }
        let base = self.workspace.song(song)?.project();
        let other = match from {
            Some(f) => {
                let id = self.idea_named(song, by, f).ok_or_else(|| Error(format!("You have no idea \"{}\" to begin from", f.trim())))?;
                self.follow(id);
                self.workspace.song(id)?.project()
            }
            None => base.clone(),
        };
        self.new_draft(song, by, at, name.into(), &other, &base);
        Ok(true)
    }
    /// Offers an idea made in one go.
    pub fn propose(&self, song: SongId, by: &Author, name: &str, text: &str, change: impl FnOnce(&mut Project) -> Result<()>) -> Result<()> {
        self.idea(song, by, 0, name, None)?;
        let Some(id) = self.draft_of(song, by, 0) else { return fail("There is no proposal") };
        self.describe_draft(id, text.into());
        self.edit(id, by, name, change)?;
        self.offer(song, by, None).map(|_| ())
    }
    pub(crate) fn idea_named(&self, song: SongId, by: &Author, name: &str) -> Option<SongId> {
        lock(&self.drafts).iter().find(|d| d.of == song && d.by == *by && !d.name.is_empty() && d.name.eq_ignore_ascii_case(name.trim())).map(|d| d.id)
    }

    /// Brings what has changed in the song since into the proposal for it.
    pub(crate) fn follow(&self, draft: SongId) {
        let mut all = lock(&self.drafts);
        let Some(d) = all.iter_mut().find(|d| d.id == draft) else { return };
        let (Ok(song), Ok(copy)) = (self.workspace.song(d.of), self.workspace.song(d.id)) else { return };
        let now = song.project();
        if Arc::ptr_eq(&now, &d.base) { return }
        let list = differences(&d.base, &now);
        if !list.is_empty() {
            let mine = copy.project();
            let mut p = (*mine).clone();
            for c in list { let _ = p.take_over(&d.base, &now, &c.part); }
            p.versions = now.versions.clone();
            copy.lock().replace(p, None);
            if Arc::ptr_eq(&mine, &d.seen) { d.seen = copy.project() }
        }
        d.base = now;
    }

    pub fn proposals(&self, song: SongId) -> Vec<Proposal> {
        let ids: Vec<SongId> = lock(&self.drafts).iter().filter(|d| d.of == song).map(|d| d.id).collect();
        ids.into_iter().filter_map(|id| {
            self.follow(id);
            let p = self.workspace.song(id).ok()?.project();
            let all = lock(&self.drafts);
            let d = all.iter().find(|d| d.id == id)?;
            Some(Proposal { id, by: d.by.clone(), ready: d.ready, text: d.text.clone(), name: d.name.clone(), about: d.about.clone(), changes: differences(&d.base, &p), song: p })
        }).collect()
    }
    /// Those that their assistant has changed since the user last saw them, as they were then. And whether the user has
    /// changed any by hand since.
    pub(crate) fn reworked(&self, song: SongId) -> (Vec<(SongId, Arc<Project>)>, bool) {
        let mut own = false;
        let l = lock(&self.drafts).iter_mut().filter(|d| d.of == song).filter_map(|d| {
            let it = self.workspace.song(d.id).ok()?;
            let (now, mine) = { let g = it.lock(); let (steps, at) = g.history(); (g.project().clone(), at > 0 && steps[at].author == Author::User) };
            if Arc::ptr_eq(&now, &d.seen) { return None }
            let was = std::mem::replace(&mut d.seen, now);
            if mine { (d.by_hand, own) = (true, true); return None }
            Some((d.id, was))
        }).collect();
        (l, own)
    }
    pub(crate) fn seen_now(&self, draft: SongId) {
        if let (Some(d), Ok(it)) = (lock(&self.drafts).iter_mut().find(|d| d.id == draft), self.workspace.song(draft)) { d.seen = it.project() }
    }
    pub(crate) fn changed_by_hand(&self, draft: SongId) -> bool {
        lock(&self.drafts).iter().any(|d| d.id == draft && d.by_hand)
    }
    /// How many proposals wait for the user, for all songs.
    pub fn offers(&self) -> usize {
        lock(&self.drafts).iter().filter(|d| d.ready).count()
    }
    /// A number that changes whenever a proposal for the song, or the song, does, or what is tried of them.
    pub fn proposals_stamp(&self, song: SongId) -> u64 {
        let of = |id| self.workspace.song(id).map_or(0, |s| s.lock().revision());
        lock(&self.drafts).iter().filter(|d| d.of == song).fold(of(song).wrapping_add(self.trial_stamp(song) << 32), |n, d| n.wrapping_mul(31).wrapping_add(of(d.id) * 2 + d.ready as u64).wrapping_add(d.id as u64 * 7919))
    }

    /// Says what one of them is.
    pub(crate) fn describe_draft(&self, draft: SongId, text: String) {
        if let Some(d) = lock(&self.drafts).iter_mut().find(|d| d.id == draft) { d.text = text }
    }
    /// Shows the user everything this assistant has for the song. What it does next is about the song itself again,
    /// unless the user wants to be asked.
    pub(crate) fn offer(&self, song: SongId, by: &Author, text: Option<String>) -> Result<Vec<Proposal>> {
        let mine = || self.proposals(song).into_iter().filter(|p| p.by == *by).collect::<Vec<_>>();
        let list = mine();
        if list.is_empty() { return fail("You have no proposal for this song. It begins with your first change, or with an idea: action `begin`") }
        if let Some(p) = list.iter().find(|p| !p.ready && p.changes.is_empty()) { return fail(format!("{} changes nothing yet", if p.name.is_empty() { "The proposal".into() } else { format!("The idea \"{}\"", p.name) })) }
        let ask = self.workspace.song(song)?.project().ask;
        let one = list.len() == 1;
        for d in lock(&self.drafts).iter_mut().filter(|d| d.of == song && d.by == *by) {
            d.ready = true;
            if !ask { d.now = None }
            match &text { Some(t) if one => d.text = t.clone(), Some(t) => d.about = t.clone(), None => {} }
        }
        self.came_back(song, by);
        Ok(mine())
    }
    /// The one the assistant works on now, at this connection. A proposal without a name goes on at the next one.
    pub(crate) fn draft_of(&self, song: SongId, by: &Author, at: u64) -> Option<SongId> {
        let all = lock(&self.drafts);
        let mine = || all.iter().filter(|d| d.of == song && d.by == *by);
        mine().find(|d| d.now == Some(at)).or_else(|| mine().find(|d| d.name.is_empty())).map(|d| d.id)
    }
    fn is_idea(&self, id: SongId) -> bool {
        lock(&self.drafts).iter().any(|d| d.id == id && !d.name.is_empty())
    }
    /// What an assistant should know about the song it reads: that this is one of its ideas.
    pub(crate) fn idea_note(&self, id: SongId) -> String {
        lock(&self.drafts).iter().find(|d| d.id == id && !d.name.is_empty()).map_or(String::new(), |d| format!("THIS IS THE SONG WITH YOUR IDEA \"{}\", which you work on now. The song itself is as it was\n", d.name))
    }

    /// An assistant takes back what it proposed. It need not be told.
    pub(crate) fn withdraw(&self, draft: SongId) -> Result<()> {
        let of = self.main_of(draft);
        self.end_draft(draft)?;
        // It may be heard just now.
        self.table(of);
        Ok(())
    }
    pub(crate) fn end_draft(&self, draft: SongId) -> Result<()> {
        lock(&self.drafts).retain(|d| d.id != draft);
        let old = lock(&self.live).remove(&draft);
        drop(old);
        self.workspace.close(draft, true)
    }

    /// Loudness of a song in LUFS. Known at once when it was measured before.
    pub fn loudness_of(&self, p: &Arc<Project>) -> Result<f64> {
        if let Some(x) = lock(&self.measured).iter().find(|x| Arc::ptr_eq(&x.0, p)) { return Ok(x.1) }
        let q = self.prepared(p, 44100, None, false, |x| crate::jobs::tell(x * 0.5))?;
        let r = self.cores.share(&[()], |_| self.play_out(&q, &Request { rate: 44100, end: Some(p.end()), ..Default::default() }, |x| crate::jobs::tell(0.5 + x * 0.5))).remove(0)?;
        let l = sound::loudness(&r.sound, r.rate)?.integrated;
        let mut all = lock(&self.measured);
        all.push((p.clone(), l));
        let n = all.len();
        if n > 12 { all.drain(..n - 12); }
        Ok(l)
    }

    /// Two songs as loud as each other: the louder one becomes quieter. Then only what is different is heard as different.
    pub fn evened(&self, a: &Arc<Project>, b: &Arc<Project>) -> Result<(Project, Project)> {
        let both = [a, b].map(|p| self.loudness_of(p));
        let [x, y] = both;
        let (x, y) = (x?, y?);
        let least = x.min(y).max(-60.0);
        Ok((louder(a, (least - x).min(0.0)), louder(b, (least - y).min(0.0))))
    }

    /// Lets another version play in place of the song, without a break and equally loud. `None` goes back to the song, with
    /// whatever is on trial.
    pub fn hear(&self, song: SongId, other: Option<(Id, Arc<Project>)>) -> Result<()> {
        let Some((id, other)) = other else { return self.hear_trial(song) };
        let live = self.live(song)?;
        let (_, b) = self.evened(&self.current(song)?, &other)?;
        live.hear(Some(Heard { id, song: Arc::new(b), base: None }));
        Ok(())
    }
    /// The song itself, as quiet as it must be to compare it with another. Heard under the number 0.
    pub fn hear_itself(&self, song: SongId, beside: &Arc<Project>) -> Result<()> {
        let live = self.live(song)?;
        let (a, _) = self.evened(&self.current(song)?, beside)?;
        live.hear(Some(Heard { id: 0, song: Arc::new(a), base: None }));
        Ok(())
    }
    /// A version, a proposal, or nothing for the song itself.
    pub fn version_song(&self, song: SongId, id: Id) -> Result<Arc<Project>> {
        if let Some(d) = self.proposals(song).into_iter().find(|d| d.id == id && self.song(song).is_ok_and(|s| s.project().version(id).is_err())) { return Ok(d.song) }
        Ok(self.song(song)?.project().version(id)?.song.clone())
    }

    pub fn main_of(&self, song: SongId) -> SongId {
        let mut song = song;
        while let Some(of) = self.workspace.song(song).ok().and_then(|s| s.of) { song = of }
        song
    }
    /// Ends the copy of a song that something worked on.
    pub(crate) fn drop_copy_song(&self, id: SongId) {
        let old = lock(&self.live).remove(&id);
        drop(old);
        let _ = self.workspace.close(id, true);
    }
}

/// The parts with these numbers. With `beats`, only the notes of one changed pattern that begin there.
pub(crate) fn picked(p: &Proposal, old: &Project, list: &[usize], beats: Option<[f64; 2]>) -> Result<Vec<Part>> {
    let parts = list.iter().map(|i| match p.changes.get(i.wrapping_sub(1)) { Some(c) => Ok(c.part.clone()), None => fail(format!("The proposal has no change {i}")) }).collect::<Result<Vec<_>>>()?;
    let Some([from, to]) = beats else { return Ok(parts) };
    let [Part::Pattern(id)] = parts[..] else { return fail("`beats` needs one change in `changes`: a pattern whose notes changed") };
    let (Ok(a), Ok(b)) = (old.pattern(id), p.song.pattern(id)) else { return fail("`beats` picks notes of a pattern that the song has already") };
    let (mut new, mut gone) = note_changes(&a.notes, &b.notes);
    for l in [&mut new, &mut gone] { l.retain(|n| n.start >= from - 1e-6 && n.start < to - 1e-6) }
    if new.is_empty() && gone.is_empty() { return fail("No notes changed between these beats") }
    Ok(vec![Part::Notes { pattern: id, gone, new }])
}
