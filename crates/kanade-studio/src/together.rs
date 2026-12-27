//! What passes between the user and assistants besides the song: what the user answered, what they point at, and who waits for them.

use std::fmt::Write;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use kanade_core::theory::note_name;
use kanade_core::{Author, Id, Note, Project, SongId};

use crate::text::{self, num};
use crate::{Studio, lock};

/// What the user looks at and has chosen. The window keeps it up to date.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Focus {
    pub song: SongId,
    /// The parts of the window that can be seen, and the one the user worked in last.
    pub seen: Vec<String>,
    pub at_work: String,
    pub track: Option<Id>,
    pub pattern: Option<Id>,
    pub notes: Vec<Note>,
    pub clips: Vec<Id>,
    /// A stretch of beats on some tracks.
    pub area: Option<(f64, f64, Vec<Id>)>,
    pub comment: Option<Id>,
}

#[derive(Default)]
pub struct Together {
    /// Answers that an assistant has not heard yet.
    said: Mutex<Vec<(Author, SongId, String)>>,
    /// Comments an assistant knows, each with how long its thread was then.
    told: Mutex<Vec<(Author, SongId, Id, usize)>>,
    waiting: Mutex<Vec<(u64, Author, SongId)>>,
    next: AtomicU64,
    focus: Mutex<Option<Focus>>,
}

/// While this lives, the window shows that an assistant waits.
pub struct Waits<'a>(&'a Together, u64);

impl Drop for Waits<'_> {
    fn drop(&mut self) {
        lock(&self.0.waiting).retain(|w| w.0 != self.1);
    }
}

impl Together {
    pub fn look(&self, f: Option<Focus>) {
        let mut now = lock(&self.focus);
        if *now != f { *now = f }
    }
    pub(crate) fn wait(&self, by: &Author, song: SongId) -> Waits<'_> {
        let n = self.next.fetch_add(1, Relaxed);
        lock(&self.waiting).push((n, by.clone(), song));
        Waits(self, n)
    }
    /// Who waits for the user, and with which song.
    pub fn waiting(&self) -> Vec<(Author, SongId)> {
        lock(&self.waiting).iter().map(|w| (w.1.clone(), w.2)).collect()
    }
    /// Has this assistant still to hear something?
    pub(crate) fn unread(&self, to: &Author, song: SongId) -> bool {
        lock(&self.said).iter().any(|x| x.0 == *to && x.1 == song)
    }
    /// A closed song has nothing more to say.
    pub(crate) fn forget(&self, song: SongId) {
        lock(&self.said).retain(|x| x.1 != song);
        lock(&self.told).retain(|x| x.1 != song);
    }
}

impl Studio {
    /// Keeps what the user answered until the assistant asks for it, or uses its next tool.
    pub(crate) fn tell_agent(&self, to: &Author, song: SongId, what: String, say: &str) {
        if *to == Author::User { return }
        let say = say.trim();
        let mut all = lock(&self.together.said);
        all.push((to.clone(), song, format!("The user {what}.{}", if say.is_empty() { String::new() } else { format!(" They say: \"{say}\"") })));
        let n = all.len();
        if n > 200 { all.drain(..n - 200); }
    }
    /// What the user answered this assistant since it was last told.
    pub(crate) fn answers(&self, to: &Author, song: SongId) -> Option<String> {
        let mut all = lock(&self.together.said);
        let mine: Vec<String> = all.iter().filter(|x| x.0 == *to && x.1 == song).map(|x| x.2.clone()).collect();
        all.retain(|x| !(x.0 == *to && x.1 == song));
        (!mine.is_empty()).then(|| mine.join("\n"))
    }
    /// Comments with something new by the user that this assistant has not seen. From now on it has.
    pub(crate) fn new_comments(&self, to: &Author, song: SongId, p: &Project) -> Option<String> {
        let mut told = lock(&self.together.told);
        let mut t = String::new();
        for c in p.comments.iter().filter(|c| !c.done && c.thread.last().is_some_and(|r| r.agent.is_none())) {
            let key = (to.clone(), song, c.id, c.thread.len());
            if told.contains(&key) { continue }
            told.retain(|x| (&x.0, x.1, x.2) != (to, song, c.id));
            told.push(key);
            t += &text::comment(p, c);
        }
        (!t.is_empty()).then(|| format!("The user wrote a comment. `comments_read` shows the notes there; answer with `comment_write`\n{t}"))
    }

    /// What the user looks at and has chosen, in words.
    pub fn focus_words(&self) -> String {
        let Some(f) = lock(&self.together.focus).clone() else { return "Kanade has no window open, or no song in it, so nothing is chosen".into() };
        let Ok(song) = self.workspace.song(f.song) else { return "No song is shown".into() };
        let (base, ideas) = (song.project(), self.table(f.song));
        // They may look at something that is only on trial.
        let p = ideas.song.clone().unwrap_or(base.clone());
        let flats = p.key.is_some_and(|k| k.flats());
        let bar = p.beats_per_bar as f64;
        let of = |t: Id| p.track(t).map_or("?".into(), |x| format!("{} [{t}]{}", x.name, if base.track(t).is_err() { ", which is only proposed" } else { "" }));
        let mut s = format!("Song {} \"{}\". The user worked last in: {}. They see: {}\n", f.song, p.name, f.at_work, f.seen.join(", "));
        if let Some(t) = f.track.filter(|t| p.track(*t).is_ok()) { let _ = writeln!(s, "Track: {}", of(t)); }
        if let Some(q) = f.pattern.and_then(|q| p.pattern(q).ok()) {
            let _ = writeln!(s, "Pattern in the piano roll: {} [{}], {} beats", q.name, q.id, num(q.length));
            if !f.notes.is_empty() {
                let l: Vec<String> = f.notes.iter().take(60).map(|n| format!("{} {} {}", note_name(n.pitch, flats), num(n.start), num(n.length))).collect();
                let _ = writeln!(s, "CHOSEN NOTES in it (note, beat, length): {}{}", l.join(", "), if f.notes.len() > 60 { format!(" and {} more", f.notes.len() - 60) } else { String::new() });
            }
        }
        let clips: Vec<String> = f.clips.iter().filter_map(|c| p.clip(*c).ok()).take(40).map(|c| format!("[{}] {} on {}, beats {} to {}", c.id, c.pattern().and_then(|q| p.pattern(q).ok()).map_or("a recording", |q| q.name.as_str()), of(c.track), num(c.start), num(c.end()))).collect();
        if !clips.is_empty() { let _ = writeln!(s, "CHOSEN CLIPS: {}{}", clips.join("; "), if f.clips.len() > clips.len() { format!(" and {} more", f.clips.len() - clips.len()) } else { String::new() }); }
        if let Some((a, b, on)) = &f.area { let _ = writeln!(s, "CHOSEN STRETCH: beats {} to {} (bars {} to {}) on {}", num(*a), num(*b), (a / bar + 1e-6) as u32 + 1, ((b / bar - 1e-6).max(0.0)) as u32 + 1, on.iter().map(|t| of(*t)).collect::<Vec<_>>().join(", ")); }
        if let Some(c) = f.comment.and_then(|c| p.comment(c).ok()) { let _ = write!(s, "Open comment:\n{}", text::comment(&p, c)); }
        if ideas.on > 0 { let _ = write!(s, "They hear and see the song with {} of the offered changes:\n{}", ideas.on, ideas.words()); }
        if let Some(l) = self.running(f.song) {
            let st = l.status();
            let _ = writeln!(s, "Playhead: beat {} (bar {}){}", num(st.beat), (st.beat / bar + 1e-6) as u32 + 1, if st.playing { ", playing" } else { "" });
            if st.other.is_some_and(|x| x != 0 && x != crate::live::TRIAL) { s += "They hear another version in place of the song\n" }
        }
        if f.notes.is_empty() && clips.is_empty() && f.area.is_none() { s += "No notes, clips or stretch are chosen\n" }
        s
    }
}
