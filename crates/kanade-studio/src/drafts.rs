//! Proposals: changes an assistant makes on a copy of a song, for the user to hear and to answer. And versions side by side.

use std::sync::Arc;

use kanade_core::{Author, Change, Error, Id, MASTER, Part, Project, Result, SongId, Target, differences, fail};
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
}

/// A proposal, as it is shown.
#[derive(Debug, Clone)]
pub struct Proposal {
    pub id: SongId,
    pub by: Author,
    pub ready: bool,
    pub text: String,
    pub changes: Vec<Change>,
    pub song: Arc<Project>,
}

/// Tools that always mean the song itself, never a proposal for it.
pub(crate) const ITSELF: [&str; 10] = ["comment_write", "comments_read", "song_save", "song_close", "show", "collection", "collection_export", "proposal", "jobs", "settings"];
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
    pub(crate) fn place_of_work(&self, song: SongId, by: &Author, tool: &str, looks: bool) -> SongId {
        let Ok(it) = self.workspace.song(song) else { return song };
        let p = it.project();
        if *by == Author::User || it.of.is_some() || !p.ask || ITSELF.contains(&tool) { return song }
        let known = lock(&self.drafts).iter().find(|d| d.of == song && d.by == *by).map(|d| d.id);
        if let Some(id) = known {
            self.follow(id);
            return id;
        }
        if looks || HARMLESS.contains(&tool) { return song }
        // Numbers for new things that the song itself will not give out meanwhile.
        let mut copy = (*p).clone();
        copy.next_id += 100_000 * (1 + lock(&self.drafts).len() as Id);
        let id = self.workspace.create_draft(copy, song).id;
        lock(&self.drafts).push(Draft { id, of: song, by: by.clone(), base: p, ready: false, text: String::new() });
        id
    }

    /// Brings what has changed in the song since into the proposal for it.
    fn follow(&self, draft: SongId) {
        let mut all = lock(&self.drafts);
        let Some(d) = all.iter_mut().find(|d| d.id == draft) else { return };
        let (Ok(song), Ok(copy)) = (self.workspace.song(d.of), self.workspace.song(d.id)) else { return };
        let now = song.project();
        if Arc::ptr_eq(&now, &d.base) { return }
        let list = differences(&d.base, &now);
        if !list.is_empty() {
            let mut p = (*copy.project()).clone();
            for c in list { let _ = p.take_over(&d.base, &now, &c.part); }
            let next = p.next_id;
            p.versions = now.versions.clone();
            p.next_id = next;
            copy.lock().replace(p, None);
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
            Some(Proposal { id, by: d.by.clone(), ready: d.ready, text: d.text.clone(), changes: differences(&d.base, &p), song: p })
        }).collect()
    }
    /// A number that changes whenever a proposal for the song, or the song, does.
    pub fn proposals_stamp(&self, song: SongId) -> u64 {
        let of = |id| self.workspace.song(id).map_or(0, |s| s.lock().revision());
        lock(&self.drafts).iter().filter(|d| d.of == song).fold(of(song), |n, d| n.wrapping_mul(31).wrapping_add(of(d.id) * 2 + d.ready as u64).wrapping_add(d.id as u64 * 7919))
    }

    pub(crate) fn describe_draft(&self, draft: SongId, ready: bool, text: Option<String>) -> Result<()> {
        let mut all = lock(&self.drafts);
        let d = all.iter_mut().find(|d| d.id == draft).ok_or_else(|| Error("There is no proposal".into()))?;
        d.ready = ready;
        if let Some(t) = text { d.text = t }
        Ok(())
    }
    pub(crate) fn draft_of(&self, song: SongId, by: &Author) -> Option<SongId> {
        lock(&self.drafts).iter().find(|d| d.of == song && d.by == *by).map(|d| d.id)
    }

    /// Takes some parts of a proposal into the song, or all of it. It ends when nothing of it is left.
    pub fn accept(&self, draft: SongId, parts: Option<&[Part]>) -> Result<()> {
        let (of, by, text) = self.known(draft)?;
        self.current(draft)?;
        self.follow(draft);
        let new = self.workspace.song(draft)?.project();
        let song = self.workspace.song(of)?;
        let old = song.project();
        let list = parts.map_or_else(|| differences(&old, &new).into_iter().map(|c| c.part).collect(), <[Part]>::to_vec);
        let label = if text.is_empty() { "Accept a proposal".into() } else { format!("Accept: {text}") };
        self.edit(of, &by, &label, |p| list.iter().try_for_each(|x| p.take_over(&old, &new, x)))?;
        self.follow(draft);
        self.end_if_empty(draft)
    }
    /// Gives up some parts of a proposal, or all of it.
    pub fn refuse(&self, draft: SongId, parts: Option<&[Part]>) -> Result<()> {
        let (of, ..) = self.known(draft)?;
        let Some(parts) = parts else { return self.end_draft(draft) };
        self.follow(draft);
        let base = self.workspace.song(of)?.project();
        let copy = self.workspace.song(draft)?;
        let mut p = (*copy.project()).clone();
        let new = p.clone();
        for x in parts { p.take_over(&new, &base, x)? }
        copy.lock().replace(p, None);
        self.end_if_empty(draft)
    }
    fn known(&self, draft: SongId) -> Result<(SongId, Author, String)> {
        lock(&self.drafts).iter().find(|d| d.id == draft).map(|d| (d.of, d.by.clone(), d.text.chars().take(60).collect())).ok_or_else(|| Error(format!("There is no proposal {draft}")))
    }
    fn end_if_empty(&self, draft: SongId) -> Result<()> {
        let (of, ..) = self.known(draft)?;
        if differences(&*self.workspace.song(of)?.project(), &*self.workspace.song(draft)?.project()).is_empty() { self.end_draft(draft) } else { Ok(()) }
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

    /// Lets another version, or a proposal, play in place of the song, without a break and equally loud. `None` goes back.
    pub fn hear(&self, song: SongId, other: Option<(Id, Arc<Project>)>) -> Result<()> {
        let live = self.live(song)?;
        let Some((id, other)) = other else { live.hear(None); return Ok(()) };
        let (_, b) = self.evened(&self.current(song)?, &other)?;
        live.hear(Some(Heard { id, song: Arc::new(b) }));
        Ok(())
    }
    /// The song itself, as quiet as it must be to compare it with another. Heard under the number 0.
    pub fn hear_itself(&self, song: SongId, beside: &Arc<Project>) -> Result<()> {
        let live = self.live(song)?;
        let (a, _) = self.evened(&self.current(song)?, beside)?;
        live.hear(Some(Heard { id: 0, song: Arc::new(a) }));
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

/// What was changed, with numbers to answer by.
pub fn words(p: &Proposal) -> String {
    let mut t = format!("Proposal {} by {}{}{}\n", p.id, p.by, if p.ready { "" } else { ", still being written" }, if p.text.is_empty() { String::new() } else { format!(": {}", p.text) });
    if p.changes.is_empty() { t += "  Nothing is changed yet\n" }
    for (i, c) in p.changes.iter().enumerate() { t += &format!("  {}. {}\n", i + 1, c.text) }
    t
}

pub(crate) fn picked(p: &Proposal, list: &[usize]) -> Result<Vec<Part>> {
    list.iter().map(|i| match p.changes.get(i.wrapping_sub(1)) { Some(c) => Ok(c.part.clone()), None => fail(format!("The proposal has no change {i}")) }).collect()
}
