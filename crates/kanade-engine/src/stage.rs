//! Levels of the layers that change while the song plays: scenes, live.

use kanade_core::Id;

/// When a change begins.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cue {
    Now,
    /// When the song passes this sample.
    At(i64),
    /// This many samples of playing after the change before it.
    After(i64),
}

#[derive(Debug, Clone)]
pub struct Change {
    pub cue: Cue,
    /// Samples.
    pub fade: i64,
    pub levels: Vec<(Id, f32)>,
}

/// Decides about the levels of layers in place of the song itself.
#[derive(Debug, Clone, Default)]
pub struct Stage {
    pub changes: Vec<Change>,
    /// Stop playing this many samples after the last change.
    pub stop: Option<i64>,
    levels: Vec<Level>,
    next: usize,
    /// Samples played since the last change.
    waited: i64,
    /// Samples that a change still takes, and takes in all.
    left: i64,
    whole: i64,
    pub(crate) played: i64,
}

#[derive(Debug, Clone, Copy)]
struct Level {
    layer: Id,
    from: f32,
    to: f32,
    before: f32,
    now: f32,
}

/// A change without a fade still takes this long, so that nothing clicks.
const LEAST: i64 = 480;

impl Stage {
    /// Begins at these levels, or goes on from what is heard now when scenes are on already.
    pub fn new(begin: Vec<(Id, f32)>, changes: Vec<Change>, stop: Option<i64>) -> Self {
        let levels = begin.iter().map(|&(layer, x)| Level { layer, from: x, to: x, before: x, now: x }).collect();
        Self { changes, stop, levels, ..Default::default() }
    }

    /// Goes on from the levels of an earlier one.
    pub(crate) fn follow(&mut self, old: &Self) {
        for l in &mut self.levels {
            if let Some(o) = old.levels.iter().find(|o| o.layer == l.layer) { *l = Level { from: o.now, to: o.now, before: o.now, ..*o } }
        }
    }

    /// Moves on by `n` samples, from `position` of the song. True when playing is to stop.
    pub(crate) fn step(&mut self, n: usize, position: i64, playing: bool) -> bool {
        let n = n as i64;
        let mut stop = false;
        if let Some(c) = self.changes.get(self.next) {
            let due = match c.cue {
                Cue::Now => true,
                Cue::At(at) => !playing || position >= at,
                Cue::After(wait) => self.waited >= wait,
            };
            if due {
                (self.whole, self.left, self.waited) = (c.fade.max(LEAST), c.fade.max(LEAST), 0);
                for l in &mut self.levels {
                    l.from = l.now;
                    if let Some(x) = c.levels.iter().find(|x| x.0 == l.layer) { l.to = x.1 }
                }
                self.next += 1;
            }
        } else if let Some(wait) = self.stop {
            stop = playing && self.waited >= wait;
        }
        self.left = (self.left - n).max(0);
        let part = if self.whole > 0 { 1.0 - self.left as f32 / self.whole as f32 } else { 1.0 };
        for l in &mut self.levels {
            l.before = l.now;
            l.now = l.from + (l.to - l.from) * part;
        }
        if playing {
            self.waited += n;
            self.played += n;
        }
        stop
    }

    /// The song has just come to `position`, perhaps to jump back from there.
    pub(crate) fn passed(&mut self, position: i64) {
        if let Some(c) = self.changes.get_mut(self.next) && matches!(c.cue, Cue::At(at) if position >= at) { c.cue = Cue::Now }
    }

    pub(crate) fn level(&self, layer: Id) -> Option<(f32, f32)> {
        self.levels.iter().find(|l| l.layer == layer).map(|l| (l.before, l.now))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_come_on_time() {
        let change = |cue, fade, x| Change { cue, fade, levels: vec![(1, x)] };
        let mut s = Stage::new(vec![(1, 0.0)], vec![change(Cue::At(1000), 1000, 1.0), change(Cue::After(3000), 0, 0.5)], Some(2000));
        let mut at = 0;
        let mut seen = vec![];
        let mut stopped = None;
        for _ in 0..100 {
            if s.step(100, at, true) { stopped = Some(at); break }
            at += 100;
            s.passed(at);
            seen.push(s.level(1).unwrap().1);
        }
        assert_eq!((seen[9], seen[14], seen[19], seen[38]), (0.0, 0.5, 1.0, 1.0));
        assert!(seen[45] == 0.5 && stopped.is_some_and(|x| (6000..6200).contains(&x)), "{seen:?} {stopped:?}");
        // A new stage begins where the old one is.
        let mut t = Stage::new(vec![(1, 0.0)], vec![], None);
        t.follow(&s);
        assert_eq!(t.level(1), Some((0.5, 0.5)));
    }
}
