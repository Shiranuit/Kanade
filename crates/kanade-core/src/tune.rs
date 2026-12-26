//! Looks at a tune as a line: where it goes, how it moves, what returns in it, and how much another one is like it.
//! It measures and does not judge: what is right depends on the music.

use std::collections::HashMap;

use crate::{Note, theory::note_name};

/// A piece of tune between two breaths.
#[derive(Debug, Clone, PartialEq)]
pub struct Phrase {
    pub start: f64,
    pub end: f64,
    pub notes: usize,
    pub last: u8,
}

/// A figure that returns.
#[derive(Debug, Clone, PartialEq)]
pub struct Figure {
    /// How many notes it has.
    pub notes: usize,
    /// Beats where it begins, and semitones it is moved by compared with the first time.
    pub at: Vec<(f64, i32)>,
    /// Only the rhythm returns, with other notes.
    pub rhythm_only: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Tune {
    /// One note at a time.
    pub line: Vec<Note>,
    pub low: u8,
    pub high: u8,
    /// The middle of it, longer notes counting more.
    pub middle: f64,
    /// Beats where its highest note begins.
    pub tops: Vec<f64>,
    /// How often it stays on a note, goes to a neighbour (1 or 2 semitones), skips (3 or 4) and leaps (5 and more), 0 to 1.
    pub moves: [f64; 4],
    /// The widest leap, in semitones, and where it lands.
    pub widest: Option<(i32, f64)>,
    /// Of the leaps, how many are followed by a turn back, 0 to 1.
    pub answered: Option<f64>,
    /// Usual length of a note, in beats.
    pub usual: f64,
    /// How many different lengths there are.
    pub lengths: usize,
    /// Share of the time that something sounds.
    pub sounding: f64,
    pub phrases: Vec<Phrase>,
    pub figures: Vec<Figure>,
    /// Share of the time each of the 12 notes sounds.
    pub weights: [f64; 12],
}

/// How much two tunes are alike, each from 0 to 1, in any key.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alike {
    /// The same notes one after the other.
    pub notes: f64,
    pub rhythm: f64,
    /// Rising and falling at the same places.
    pub outline: f64,
    /// Semitones between their middles.
    pub apart: f64,
    /// Beats of a usual note in the second for one beat in the first.
    pub slower: f64,
}

fn semis(a: &Note, b: &Note) -> i32 {
    b.pitch as i32 - a.pitch as i32
}
/// The highest note at each moment; a note ends where the next one begins.
fn line(notes: &[Note]) -> Vec<Note> {
    let mut l: Vec<Note> = notes.iter().filter(|n| n.length > 0.0).cloned().collect();
    l.sort_by(|a, b| a.start.total_cmp(&b.start).then(b.pitch.cmp(&a.pitch)));
    let mut out: Vec<Note> = vec![];
    for n in l {
        if let Some(last) = out.last_mut() {
            if n.start - last.start < 0.06 { continue }
            // A lower note under a held one belongs to the accompaniment.
            if n.end() <= last.end() + 0.01 && n.pitch < last.pitch { continue }
            last.length = last.length.min(n.start - last.start);
        }
        out.push(n);
    }
    out
}
/// Lengths from one beginning to the next, in steps that the ear tells apart.
fn paces(l: &[Note]) -> Vec<i32> {
    l.windows(2).map(|w| ((w[1].start - w[0].start).max(0.05).log2() * 2.0).round() as i32).collect()
}

/// Longest figures of three notes and more that return without overlapping.
fn figures(l: &[Note]) -> Vec<Figure> {
    let pace = paces(l);
    let mut out: Vec<Figure> = vec![];
    for rhythm_only in [false, true] {
        let mut taken = vec![false; l.len()];
        // The rhythm alone says little when all notes are equally long.
        for size in (if rhythm_only { 5 } else { 3 }..=12.min(l.len() / 2)).rev() {
            let mut seen: HashMap<Vec<(i32, i32)>, Vec<usize>> = HashMap::new();
            for i in 0..=l.len() - size {
                // The last note may be held longer or shorter.
                let k: Vec<(i32, i32)> = (i..i + size - 1).map(|j| (if rhythm_only { 0 } else { semis(&l[j], &l[j + 1]) }, pace[j])).collect();
                if rhythm_only && k.iter().all(|x| x.1 == k[0].1) || !rhythm_only && k.iter().all(|x| x.0 == 0) { continue }
                let at = seen.entry(k).or_default();
                if at.last().is_none_or(|x| x + size <= i) { at.push(i) }
            }
            let mut found: Vec<Vec<usize>> = seen.into_values().map(|at| at.into_iter().filter(|i| !taken[*i..i + size].contains(&true)).collect::<Vec<_>>()).filter(|at| at.len() > 1).collect();
            found.sort_by_key(|at| (usize::MAX - at.len(), at[0]));
            for at in found {
                if at.iter().any(|i| taken[*i..i + size].contains(&true)) { continue }
                at.iter().for_each(|i| taken[*i..i + size].fill(true));
                let f = Figure { notes: size, at: at.iter().map(|i| (l[*i].start, semis(&l[at[0]], &l[*i]))).collect(), rhythm_only };
                // A rhythm that is known as a figure already is no news.
                if !(rhythm_only && out.iter().any(|x| !x.rhythm_only && f.at.iter().all(|a| x.at.iter().any(|b| b.0 == a.0)))) { out.push(f) }
            }
        }
    }
    out.sort_by_key(|f| (f.rhythm_only, usize::MAX - f.notes * f.at.len()));
    out
}

impl Tune {
    pub fn of(notes: &[Note]) -> Option<Self> {
        let l = line(notes);
        if l.len() < 3 { return None }
        let time: f64 = l.iter().map(|n| n.length).sum();
        let (low, high) = (l.iter().map(|n| n.pitch).min()?, l.iter().map(|n| n.pitch).max()?);
        let steps: Vec<i32> = l.windows(2).map(|w| semis(&w[0], &w[1])).collect();
        let share = |f: &dyn Fn(i32) -> bool| steps.iter().filter(|s| f(s.abs())).count() as f64 / steps.len() as f64;
        let widest = steps.iter().enumerate().max_by_key(|s| (s.1.abs(), usize::MAX - s.0)).filter(|s| *s.1 != 0).map(|(i, s)| (*s, l[i + 1].start));
        let leaps: Vec<bool> = steps.windows(2).filter(|w| w[0].abs() >= 5).map(|w| w[0].signum() == -w[1].signum()).collect();
        let mut long: Vec<f64> = l.iter().map(|n| n.length).collect();
        long.sort_by(f64::total_cmp);
        let usual = long[long.len() / 2];
        let mut kinds: Vec<i32> = long.iter().map(|x| (x.max(0.05).log2() * 2.0).round() as i32).collect();
        kinds.dedup();
        // A breath is a rest of its own, or a note much longer than usual.
        let mut phrases = vec![];
        let mut first = 0;
        for i in 0..l.len() {
            let gap = l.get(i + 1).map_or(f64::INFINITY, |n| n.start - l[i].end());
            let held = l[i].length >= (usual * 2.9).max(2.0) && i > first + 1;
            if gap >= (usual * 0.5).max(0.45) || held || i + 1 == l.len() {
                phrases.push(Phrase { start: l[first].start, end: l[i].end(), notes: i + 1 - first, last: l[i].pitch });
                first = i + 1;
            }
        }
        let mut weights = [0.0; 12];
        for n in &l { weights[n.pitch as usize % 12] += n.length / time }
        Some(Self {
            low, high,
            middle: l.iter().map(|n| n.pitch as f64 * n.length).sum::<f64>() / time,
            tops: l.iter().filter(|n| n.pitch == high).map(|n| n.start).collect(),
            moves: [share(&|s| s == 0), share(&|s| s == 1 || s == 2), share(&|s| s == 3 || s == 4), share(&|s| s >= 5)],
            widest,
            answered: (!leaps.is_empty()).then(|| leaps.iter().filter(|x| **x).count() as f64 / leaps.len() as f64),
            usual, lengths: kinds.len(),
            sounding: (time / (l[l.len() - 1].end() - l[0].start)).min(1.0),
            phrases, figures: figures(&l), weights,
            line: l,
        })
    }

    /// Its height at a place from 0 to 1.
    fn at(&self, x: f64) -> f64 {
        let (a, b) = (self.line[0].start, self.line[self.line.len() - 1].end());
        let beat = a + (b - a) * x;
        self.line.iter().rev().find(|n| n.start <= beat + 1e-9).unwrap_or(&self.line[0]).pitch as f64
    }

    pub fn alike(&self, other: &Self) -> Alike {
        let steps = |t: &Self| t.line.windows(2).map(|w| semis(&w[0], &w[1])).collect::<Vec<_>>();
        // A tune that is played twice as slowly has the same rhythm.
        let rhythm = |t: &Self| { let p = paces(&t.line); let mut s = p.clone(); s.sort(); let m = s[s.len() / 2]; p.iter().map(|x| x - m).collect::<Vec<_>>() };
        // How the heights go together, both sampled at 48 places.
        let heights = |t: &Self| (0..48).map(|i| t.at((i as f64 + 0.5) / 48.0)).collect::<Vec<_>>();
        let (x, y) = (heights(self), heights(other));
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let (mx, my) = (mean(&x), mean(&y));
        let (xy, xx, yy) = x.iter().zip(&y).fold((0.0, 0.0, 0.0), |s, (a, b)| (s.0 + (a - mx) * (b - my), s.1 + (a - mx).powi(2), s.2 + (b - my).powi(2)));
        Alike {
            // A neighbour that is one or two semitones off is half as wrong as any other.
            notes: near(&steps(self), &steps(other), |a, b| match (a - b).abs() { 0 => 0.0, 1 | 2 if a.signum() == b.signum() => 0.5, _ => 1.0 }),
            rhythm: near(&rhythm(self), &rhythm(other), |a, b| ((a - b).abs() as f64 * 0.5).min(1.0)),
            outline: if xx * yy == 0.0 { 0.0 } else { (xy / (xx * yy).sqrt()).max(0.0) },
            apart: other.middle - self.middle,
            slower: other.usual / self.usual,
        }
    }

    pub fn words(&self, flats: bool) -> String {
        use std::fmt::Write;
        let name = |p: u8| note_name(p, flats);
        let num = |x: f64| ((x * 100.0).round() / 100.0).to_string();
        let per = |x: f64| format!("{:.0} %", x * 100.0);
        let (from, to) = (self.line[0].start, self.line[self.line.len() - 1].end());
        let mut t = format!("{} notes from {} to {} ({} semitones), around {}\n", self.line.len(), name(self.low), name(self.high), self.high - self.low, name(self.middle.round() as u8));
        let places = |l: &[f64]| { let s = l.iter().take(6).map(|x| num(*x)).collect::<Vec<_>>().join(", "); if l.len() > 6 { s + "..." } else { s } };
        let _ = writeln!(t, "highest: {} {} at beat {}; the first time after {} of the tune", name(self.high), if self.tops.len() == 1 { "once".into() } else { format!("{} times", self.tops.len()) }, places(&self.tops), per((self.tops[0] - from) / (to - from)));
        let kinds = ["stay", "to a neighbour", "skip (3 or 4 semitones)", "leap (5 or more)"];
        let _ = write!(t, "moves: {}", kinds.iter().zip(self.moves).filter(|m| m.1 > 0.0).map(|(k, x)| format!("{} {k}", per(x))).collect::<Vec<_>>().join(", "));
        if let Some((s, at)) = self.widest { let _ = write!(t, "; the widest goes {} {} at beat {}", s.abs(), if s > 0 { "up" } else { "down" }, num(at)); }
        if let Some(x) = self.answered { let _ = write!(t, "; {} of the leaps turn back afterwards", per(x)); }
        let _ = write!(t, "\nlengths: usually {} beats, {} different ones; sound {} of the time\n", num(self.usual), self.lengths, per(self.sounding));
        let _ = writeln!(t, "outline: {}", (0..12).map(|i| name(self.at((i as f64 + 0.5) / 12.0) as u8)).collect::<Vec<_>>().join(" "));
        let _ = writeln!(t, "phrases: {}", self.phrases.iter().map(|p| format!("{}-{} ({} notes, ends on {})", num(p.start), num(p.end), p.notes, name(p.last))).collect::<Vec<_>>().join(", "));
        let mut w: Vec<(usize, f64)> = self.weights.iter().copied().enumerate().filter(|w| w.1 > 0.0).collect();
        w.sort_by(|a, b| b.1.total_cmp(&a.1));
        let _ = writeln!(t, "notes by time: {}", w.iter().map(|(p, x)| format!("{} {}", crate::theory::pitch_class_name(*p as u8, flats), per(*x))).collect::<Vec<_>>().join(", "));
        if self.figures.is_empty() { t += "nothing returns in it\n" }
        for f in self.figures.iter().take(6) {
            let _ = writeln!(t, "returns: {} of {} notes at beat {}", if f.rhythm_only { "a rhythm" } else { "a figure" }, f.notes, f.at.iter().map(|(b, s)| if *s == 0 || f.rhythm_only { num(*b) } else { format!("{} ({s:+} semitones)", num(*b)) }).collect::<Vec<_>>().join(", "));
        }
        t
    }
}

impl Alike {
    pub fn words(&self) -> String {
        // Tunes made by chance in one scale stay under these in 19 of 20 cases (see the test `chance`).
        let say = |x: f64, chance: f64| {
            let over = (x - chance) / (1.0 - chance);
            if over > 0.75 { "nearly the same" } else if over > 0.4 { "alike" } else if over > 0.0 { "somewhat alike" } else { "no more alike than by chance" }
        };
        let mut t = format!("steps between notes: {} ({:.0} %), rhythm: {} ({:.0} %), outline: {} ({:.0} %)\n", say(self.notes, 0.41), self.notes * 100.0, say(self.rhythm, 0.54), self.rhythm * 100.0, say(self.outline, 0.69), self.outline * 100.0);
        t += &format!("the second lies {:.0} semitones {}, and its notes are usually {}\n", self.apart.abs(), if self.apart >= 0.0 { "higher" } else { "lower" }, if (self.slower - 1.0).abs() < 0.1 { "as long".into() } else if self.slower > 1.0 { format!("{:.1} times as long", self.slower) } else { format!("{:.1} times shorter", 1.0 / self.slower) });
        t
    }
}

/// How near two rows are: 1 when equal, 0 when nothing fits. Counts what must be put in, left out or changed.
fn near(a: &[i32], b: &[i32], cost: impl Fn(i32, i32) -> f64) -> f64 {
    let mut row: Vec<f64> = (0..=b.len()).map(|i| i as f64).collect();
    for (i, x) in a.iter().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i as f64 + 1.0);
        for (j, y) in b.iter().enumerate() {
            let new = (before + cost(*x, *y)).min(row[j] + 1.0).min(row[j + 1] + 1.0);
            before = std::mem::replace(&mut row[j + 1], new);
        }
    }
    1.0 - row[b.len()] / a.len().max(b.len()).max(1) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune(text: &str) -> Tune {
        Tune::of(&crate::notation::melody(text, 0.0, 100).unwrap().0).unwrap()
    }

    #[test]
    fn a_line_is_described() {
        let t = tune("D4:1 E4:1 F4:1 A4:3 r:1 D4:1 E4:1 F4:1 C5:4");
        assert_eq!((t.low, t.high, t.tops.clone()), (62, 72, vec![10.0]));
        assert_eq!(t.phrases.len(), 2);
        assert_eq!((t.phrases[0].last, t.phrases[1].start), (69, 7.0));
        assert_eq!(t.widest, Some((-7, 7.0)));
        assert_eq!(t.figures[0].at, [(0.0, 0), (7.0, 0)]);
        let w = t.words(false);
        assert!(w.contains("C5 once at beat 10") && w.contains("a figure of 3 notes at beat 0, 7"), "{w}");
    }

    #[test]
    fn a_moved_figure_is_found_and_chords_give_their_highest_note() {
        let t = tune("C4:1 E4:.5 G4:1.5 D4:1 F#4:.5 A4:1.5");
        assert_eq!(t.figures[0].at, [(0.0, 0), (3.0, 2)]);
        let c = Tune::of(&crate::notation::melody("[C3 E4]:1 [G3 F4]:1 [C3 G4]:2", 0.0, 100).unwrap().0).unwrap();
        assert_eq!(c.line.iter().map(|n| n.pitch).collect::<Vec<_>>(), [64, 65, 67]);
    }

    #[test]
    fn likeness_does_not_depend_on_key_or_speed() {
        let a = tune("D4:1 E4:1 F4:2 A4:1 G4:1 F4:2 E4:1 D4:3");
        let same = a.alike(&tune("G4:2 A4:2 A#4:4 D5:2 C5:2 A#4:4 A4:2 G4:6"));
        assert!(same.notes > 0.99 && same.rhythm > 0.99 && same.outline > 0.99, "{same:?}");
        assert!((same.apart - 5.0).abs() < 0.01 && same.slower == 2.0);
        let other = a.alike(&tune("C6:.5 A5:.5 F5:.5 D5:2 C6:.5 G5:.5 E5:.5 C5:2 D5:.5"));
        assert!(other.notes < 0.45 && other.outline < 0.5, "{other:?}");
    }

    /// Tunes made by chance in one scale, moving mostly by steps: what `alike` says when there is nothing to find.
    #[test]
    #[ignore]
    fn chance() {
        let mut seed = 7u64;
        let mut dice = |n: usize| { seed ^= seed << 13; seed ^= seed >> 7; seed ^= seed << 17; (seed >> 20) as usize % n };
        let scale = [60, 62, 63, 65, 67, 68, 70, 72, 74, 75, 77, 79, 80, 82, 84];
        let tunes: Vec<Tune> = (0..60).map(|_| {
            let (mut at, mut i) = (0.0, 4 + dice(6));
            let notes: Vec<Note> = (0..24).map(|_| {
                let long = [0.5, 0.5, 1.0, 1.0, 1.0, 1.5, 2.0, 3.0][dice(8)];
                let n = Note::new(at, long, scale[i], 100);
                at += long;
                i = (i as i32 + [-3, -2, -1, -1, -1, 0, 1, 1, 1, 2, 4][dice(11)]).clamp(0, 14) as usize;
                n
            }).collect();
            Tune::of(&notes).unwrap()
        }).collect();
        for (name, f) in [("notes", (|a| a.notes) as fn(Alike) -> f64), ("rhythm", |a| a.rhythm), ("outline", |a| a.outline)] {
            let mut l: Vec<f64> = (0..60).flat_map(|i| (0..i).map(move |j| (i, j))).map(|(i, j)| f(tunes[i].alike(&tunes[j]))).collect();
            l.sort_by(f64::total_cmp);
            println!("{name}: usually {:.2}, one in twenty over {:.2}, one in a hundred over {:.2}", l[l.len() / 2], l[l.len() * 19 / 20], l[l.len() * 99 / 100]);
        }
    }
}
