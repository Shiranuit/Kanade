//! Which tracks play themselves, and which rest while their kept sound plays.
//!
//! Going over takes a moment in which both play, so that nobody hears it. A track that is only looked at first plays
//! along unheard, until its long notes and echoes are as they would be.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kanade_core::Id;
use kanade_engine::{Stand, Stands};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Phase {
    /// Both play while the kept sound takes over.
    Down,
    Asleep,
    /// Plays along unheard.
    Warm,
    /// Both play while the track takes over.
    Up,
}

#[derive(Debug)]
struct Side {
    whole: PathBuf,
    round: Option<PathBuf>,
    phase: Phase,
    since: Instant,
    frozen: bool,
}

/// Longer than one goes over into the other, with room for a late block.
const FADE: Duration = Duration::from_millis(150);
const WARM: Duration = Duration::from_secs(4);

#[derive(Default)]
pub(crate) struct Turns(BTreeMap<Id, Side>);

/// What is known of a track that might rest.
pub(crate) struct Track {
    pub id: Id,
    /// What is kept of it as it is now.
    pub kept: Option<(PathBuf, Option<PathBuf>)>,
    pub frozen: bool,
    /// Wanted awake, and if so whether at once.
    pub awake: Option<bool>,
}

impl Turns {
    /// Decides anew after something has changed. `known` tells tracks that have played themselves before.
    pub fn decide(&mut self, tracks: Vec<Track>, playing: bool, known: impl Fn(Id) -> bool, now: Instant) {
        let mut old = std::mem::take(&mut self.0);
        for t in tracks {
            let side = old.remove(&t.id);
            let new = |whole, round, phase| Side { whole, round, phase, since: now, frozen: t.frozen };
            let side = match (t.kept, t.awake, side) {
                (Some((whole, round)), None, None) => new(whole, round, if playing && known(t.id) { Phase::Down } else { Phase::Asleep }),
                (Some((whole, round)), None, Some(s)) => {
                    let phase = match s.phase { Phase::Warm | Phase::Up => Phase::Down, p => p };
                    let since = if phase == s.phase { s.since } else { now };
                    Side { since, ..new(whole, round, phase) }
                }
                (kept, awake, Some(s)) => {
                    // What was kept no longer fits when the track has changed. Then it plays itself at once.
                    let fits = kept.is_some_and(|k| k.0 == s.whole);
                    let phase = match s.phase {
                        Phase::Asleep if fits && awake == Some(false) => Phase::Warm,
                        Phase::Warm if fits && awake == Some(false) => Phase::Warm,
                        _ => Phase::Up,
                    };
                    Side { since: if phase == s.phase { s.since } else { now }, phase, ..s }
                }
                (_, _, None) => continue,
            };
            self.0.insert(t.id, side);
        }
        self.pass(playing, now);
    }

    /// Time goes by. True when a track goes on to its next part.
    pub fn pass(&mut self, playing: bool, now: Instant) -> bool {
        let mut any = false;
        self.0.retain(|_, s| loop {
            // Nothing to hide while the song stands still.
            let over = |d: Duration| !playing || now.duration_since(s.since) >= d;
            s.phase = match s.phase {
                Phase::Down if over(FADE) => Phase::Asleep,
                Phase::Warm if over(WARM) => Phase::Up,
                Phase::Up if over(FADE) => { any = true; break false }
                _ => break true,
            };
            (s.since, any) = (now, true);
        });
        any
    }

    pub fn stands(&self) -> Stands {
        self.0.iter().map(|(id, s)| (*id, Stand { whole: Some(s.whole.clone()), round: s.round.clone(), own: s.phase != Phase::Asleep, heard: s.phase != Phase::Up, unload: s.frozen })).collect::<HashMap<_, _>>()
    }
    pub fn resting(&self) -> Vec<Id> {
        self.0.iter().filter(|(_, s)| matches!(s.phase, Phase::Down | Phase::Asleep)).map(|(id, _)| *id).collect()
    }
    pub fn rests(&self, id: Id) -> bool {
        self.0.contains_key(&id)
    }
    /// Does a track rest that the user has not frozen?
    pub fn by_itself(&self) -> bool {
        self.0.values().any(|s| !s.frozen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_goes_over_and_comes_back() {
        let kept = |n: &str| Some((PathBuf::from(n), None));
        let one = |kept, awake| vec![Track { id: 1, kept, frozen: false, awake }];
        let (mut t, start) = (Turns::default(), Instant::now());
        let at = |ms: u64| start + Duration::from_millis(ms);
        let how = |t: &Turns| t.stands().get(&1).map(|s| (s.own, s.heard));
        t.decide(one(None, None), true, |_| true, at(0));
        assert_eq!(how(&t), None);
        t.decide(one(kept("a"), None), true, |_| true, at(10));
        assert_eq!(how(&t), Some((true, true)));
        assert!(!t.pass(true, at(100)) && t.pass(true, at(200)));
        assert_eq!(how(&t), Some((false, true)));
        // Looked at: plays along first. The clock does not begin again with every change elsewhere.
        for ms in [1000, 2000, 4000] { t.decide(one(kept("a"), Some(false)), true, |_| true, at(ms)); assert_eq!(how(&t), Some((true, true))) }
        assert!(t.pass(true, at(5100)));
        assert_eq!(how(&t), Some((true, false)));
        assert!(t.pass(true, at(5300)) && how(&t).is_none());
        // Changed while it rests: at once.
        t.decide(one(kept("a"), None), false, |_| true, at(6000));
        assert_eq!(how(&t), Some((false, true)));
        t.decide(one(None, None), true, |_| true, at(6100));
        assert_eq!(how(&t), Some((true, false)));
        // A song that is opened with all its sounds kept never plays itself.
        let mut t = Turns::default();
        t.decide(one(kept("a"), None), true, |_| false, at(0));
        assert_eq!((how(&t), t.resting(), t.by_itself()), (Some((false, true)), vec![1], true));
    }
}
