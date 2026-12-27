//! Plays written notes the way a player would: phrases that swell and end, strokes of different strength, slides and
//! vibrato that are never twice the same. It changes how the notes are played, never which notes they are.

use serde::{Deserialize, Serialize};

use crate::{Note, Result, fail};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Player {
    /// Flutes, reeds, brass and voices: they breathe between phrases.
    Wind,
    /// Violins and other strings with a bow.
    Bowed,
    /// Koto, harp, guitar: each stroke has its own strength, and chords are rolled.
    Plucked,
    /// Drums and mallets.
    Struck,
}

pub const PLAYERS: [(Player, &str); 4] = [(Player::Wind, "A wind player or singer"), (Player::Bowed, "A bowed string"), (Player::Plucked, "A plucked string"), (Player::Struck, "A drummer")];

impl Player {
    /// Which one suits an instrument of this name.
    pub fn of(name: &str) -> Self {
        let n = name.to_lowercase();
        // Words that begin so: a flute is no lute.
        let has = |l: &[&str]| n.split(|c: char| !c.is_alphanumeric()).any(|w| l.iter().any(|x| w.starts_with(x)));
        if has(&["bassoon", "woodwind", "clarinet", "sax"]) { return Self::Wind }
        if has(&["drum", "taiko", "perc", "timpani", "snare", "wood", "metal", "cymbal", "tubular", "marimba", "xylo", "glocken", "vibra", "bell", "gong", "chime", "mallet"]) { Self::Struck }
        else if has(&["koto", "shamisen", "biwa", "harp", "guitar", "lute", "zither", "pluck", "banjo", "piano", "dulcimer", "pizz", "mandolin", "sitar", "music box", "celesta", "kalimba"]) { Self::Plucked }
        else if has(&["violin", "viola", "cello", "string", "bass", "contrabass", "erhu", "fiddle"]) { Self::Bowed }
        else { Self::Wind }
    }
}

/// Says what was done.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Played {
    pub phrases: usize,
    pub softest: u8,
    pub loudest: u8,
    pub slides: usize,
    pub falls: usize,
    pub carried: usize,
    pub rolled: usize,
}

impl Played {
    pub fn words(&self) -> String {
        let mut l = vec![format!("strengths from {} to {}", self.softest, self.loudest)];
        for (n, one, many) in [(self.phrases, "phrase", "phrases"), (self.slides, "slide", "slides"), (self.carried, "note carried on from the one before", "notes carried on from the one before"), (self.falls, "fall at an end", "falls at an end"), (self.rolled, "rolled chord", "rolled chords")] {
            if n > 0 { l.push(format!("{n} {}", if n == 1 { one } else { many })) }
        }
        l.join(", ")
    }
}

/// Chance that is the same each time for the same seed. From 0 to 1.
struct Chance(u32);
impl Chance {
    fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f64 / u32::MAX as f64
    }
    fn between(&mut self, a: f64, b: f64) -> f64 {
        a + (b - a) * self.next()
    }
    /// Leans towards the middle of -1 to 1, as people do.
    fn around(&mut self) -> f64 {
        self.next() + self.next() - 1.0
    }
    fn hit(&mut self, p: f64) -> bool {
        self.next() < p
    }
}

/// Notes that begin together.
const TOGETHER: f64 = 0.04;

/// Performs notes in place, and gives how loud the line moves in dB, for the pattern's swell (empty for what dies away by
/// itself). `much` is from 0, as written, to 1, very free. `bar` is the length of a bar in beats.
pub fn perform(notes: &mut [Note], how: Player, much: f64, bar: f64, seed: u32) -> Result<(Played, Vec<(f64, f32)>)> {
    if !(0.0..=1.5).contains(&much) { return fail("`much` is from 0, as written, to 1, very free") }
    let mut done = Played { softest: 127, ..Default::default() };
    if notes.is_empty() { return Ok((Played::default(), vec![])) }
    notes.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    let mut chance = Chance(seed.wrapping_mul(2_654_435_761) ^ 0x9e37_79b9 | 1);
    let mut groups: Vec<std::ops::Range<usize>> = vec![];
    for i in 0..notes.len() {
        match groups.last_mut() { Some(g) if notes[i].start - notes[g.start].start < TOGETHER => g.end = i + 1, _ => groups.push(i..i + 1) }
    }
    let swell = match how {
        Player::Wind | Player::Bowed => line(notes, &groups, how, much, &mut chance, &mut done),
        Player::Plucked | Player::Struck => { strokes(notes, &groups, how, much, bar, &mut chance, &mut done); vec![] }
    };
    for n in notes.iter_mut() {
        n.start = n.start.max(0.0);
        (done.softest, done.loudest) = (done.softest.min(n.velocity), done.loudest.max(n.velocity));
    }
    Ok((done, swell))
}

/// Once the notes of a pattern waver by themselves, an instrument that wavers as well would do it twice, and steadily:
/// its own `vibrato` knob goes to 0. Tells which tracks that was.
pub fn one_vibrato(p: &mut crate::Project, pattern: crate::Id) -> Vec<String> {
    if !p.pattern(pattern).is_ok_and(|q| q.notes.iter().any(|n| n.bend.vibrato > 0.0)) { return vec![] }
    let on: Vec<crate::Id> = p.clips.iter().filter(|c| c.pattern() == Some(pattern)).map(|c| c.track).collect();
    p.tracks.iter_mut().filter(|t| on.contains(&t.id)).filter_map(|t| {
        let crate::Source::Instrument(i) = &mut t.source else { return None };
        if !matches!(**i, crate::Instrument::Patch(_)) { return None }
        let crate::Instrument::Patch(x) = std::sync::Arc::make_mut(i) else { return None };
        let k = x.knobs.iter_mut().find(|k| k.name == "vibrato" && k.value > 0.0 && k.low <= 0.0)?;
        k.value = 0.0;
        Some(t.name.clone())
    }).collect()
}

fn louder(n: &mut Note, by: f64) {
    n.velocity = (n.velocity as f64 + by).round().clamp(12.0, 122.0) as u8
}

fn line(notes: &mut [Note], groups: &[std::ops::Range<usize>], how: Player, much: f64, c: &mut Chance, done: &mut Played) -> Vec<(f64, f32)> {
    // A phrase ends where the player can breathe: at a longer rest, or a shorter one after a long note.
    let mut phrases: Vec<std::ops::Range<usize>> = vec![];
    let end = |notes: &[Note], g: &std::ops::Range<usize>| notes[g.clone()].iter().map(Note::end).fold(0.0, f64::max);
    for (i, g) in groups.iter().enumerate() {
        let new = i == 0 || { let e = end(notes, &groups[i - 1]); let rest = notes[g.start].start - e; rest >= 0.9 || (rest >= 0.4 && e - notes[groups[i - 1].start].start >= 1.9) };
        if new { phrases.push(i..i + 1) } else if let Some(p) = phrases.last_mut() { p.end = i + 1 }
    }
    done.phrases = phrases.len();
    let mut swell: Vec<(f64, f32)> = vec![];
    let mut before: Vec<Vec<(i32, i64)>> = vec![];
    let mut last_slide = 0.0;
    let mut tied: Vec<bool> = groups.iter().map(|g| notes[g.start].bend.joined).collect();
    for (which, ph) in phrases.iter().enumerate() {
        let top = |notes: &[Note], i: usize| notes[groups[i].clone()].iter().map(|n| n.pitch).max().unwrap_or(0) as f64;
        // It grows towards its highest and longest note, rather late than early.
        let peak = ph.clone().max_by(|&a, &b| {
            let s = |i: usize| top(notes, i) + 1.2 * notes[groups[i].start].length.min(3.0) + (i - ph.start) as f64 / ph.len() as f64;
            s(a).total_cmp(&s(b))
        }).unwrap_or(ph.start);
        // The same phrase again is an echo of the first.
        let shape: Vec<(i32, i64)> = ph.clone().map(|i| (top(notes, i) as i32 - top(notes, ph.start) as i32, ((notes[groups[i].start].start - notes[groups[ph.start].start].start) * 4.0).round() as i64)).collect();
        let again = shape.len() > 1 && before.contains(&shape);
        before.push(shape);
        // Not every note is tongued or bowed anew: near ones are carried along on the same breath.
        for i in ph.clone().skip(1).filter(|i| *i != peak) {
            if groups[i].len() > 1 || groups[i - 1].len() > 1 || tied[i] { continue }
            let (x, y) = (&notes[groups[i - 1].start], &notes[groups[i].start]);
            let near = (1..=5).contains(&x.pitch.abs_diff(y.pitch)) && (y.start - x.end()).abs() < 0.06 && y.bend.from == 0.0 && x.bend.to == 0.0;
            tied[i] = near && c.hit(if how == Player::Wind { 0.55 } else { 0.3 } * much);
        }
        let level = if again { -8.0 } else { 3.0 * c.around() } * much;
        let (a, b) = (notes[groups[ph.start].start].start, end(notes, &groups[ph.end - 1]));
        for i in ph.clone() {
            let place = if i <= peak { if peak == ph.start { 1.0 } else { (i - ph.start) as f64 / (peak - ph.start) as f64 } } else { 1.0 - 1.15 * (i - peak) as f64 / (ph.end - 1 - peak).max(1) as f64 };
            let next_long = i + 1 < ph.end && notes[groups[i + 1].start].length > notes[groups[i].start].length * 1.4;
            let first = i == ph.start;
            let late = if first { c.between(0.0, 0.045) } else { 0.018 * c.around() } * much;
            let by = level + much * (20.0 * place - 11.0 + 4.0 * c.around());
            let vary = (c.between(4.3, 5.5), c.next(), c.next());
            let after = groups.get(i + 1).map(|g| notes[g.start].start);
            let carried = tied[i];
            for n in &mut notes[groups[i].clone()] {
                // Little notes on the way to a long one are light.
                louder(n, by - if n.length < 0.8 && next_long { 7.0 * much } else { 0.0 });
                n.start += late;
                n.length = (n.length - late).max(0.05);
                let long = n.length;
                let e = &mut n.bend;
                if carried && !e.joined { (e.joined, e.slide) = (true, if c.hit(0.15) { c.between(0.1, 0.2) as f32 } else { 0.0 }) }
                // Slides: gone from short notes, and never twice alike.
                if e.from != 0.0 && !e.joined {
                    if long < 0.9 && c.hit(0.6 * much) { (e.from, e.slide) = (0.0, 0.0) } else if much > 0.0 {
                        let mut to = c.between(0.4, 1.0);
                        if (to - last_slide as f64).abs() < 0.15 { to = if to > 0.7 { to - 0.3 } else { to + 0.3 } }
                        last_slide = to;
                        e.from *= (1.0 - much.min(1.0) * (1.0 - to)) as f32;
                        e.slide = c.between(0.08, 0.16 + 0.05 * long.min(4.0)) as f32;
                    }
                } else if first && long >= 1.4 && !e.joined && c.hit(if how == Player::Wind { 0.4 } else { 0.2 } * much) {
                    (e.from, e.slide) = (-(c.between(0.4, 1.6)) as f32, c.between(0.08, 0.3) as f32)
                }
                let last = i + 1 == ph.end;
                // The breath finds the pitch a moment after it begins, most often from below.
                if how == Player::Wind && much > 0.0 && e.from == 0.0 && !e.joined { (e.from, e.slide) = ((c.between(0.08, 0.35) * much * if c.hit(0.2) { 0.6 } else { -1.0 }) as f32, c.between(0.05, 0.14) as f32) }
                // A held note opens and lets go, unless the next one goes on from it.
                let goes_on = tied.get(i + 1).copied().unwrap_or(false);
                if long >= 1.2 && e.swell == 0.0 && !goes_on { e.swell = (much * c.between(3.0, 6.0 + long.min(4.0)) * if how == Player::Wind { 1.0 } else { 0.7 }) as f32 }
                // An end that sinks belongs to the end of a phrase.
                if e.to != 0.0 && !last && c.hit(0.7 * much) { (e.to, e.fall) = (0.0, 0.0) }
                else if e.to != 0.0 && much > 0.0 { (e.to, e.fall) = (e.to * c.between(0.5, 1.3) as f32, c.between(0.25, 0.6) as f32) }
                else if last && how == Player::Wind && long >= 1.9 && c.hit(0.35 * much) { (e.to, e.fall) = (-(c.between(0.4, 1.0)) as f32, c.between(0.3, 0.6) as f32) }
                // Vibrato is what a long note does later on.
                if much > 0.0 {
                    if long < 0.95 || (!last && long < 3.0 && vary.1 < 0.3) { (e.vibrato, e.delay, e.speed) = (0.0, 0.0, 0.0) } else {
                        let deep = 6.0 + 4.0 * long.min(4.0) + 8.0 * vary.1;
                        (e.vibrato, e.delay, e.speed) = ((deep * if how == Player::Bowed { 0.8 } else { 1.0 }) as f32, (long * (0.28 + 0.27 * vary.2)) as f32, vary.0 as f32)
                    }
                }
                done.slides += (e.from.abs() >= 0.4 && !e.joined) as usize;
                done.carried += e.joined as usize;
                done.falls += (e.to != 0.0) as usize;
                // Room for a breath before the next phrase.
                if last && how == Player::Wind && let Some(x) = after && x - n.end() < 0.2 { n.length = (n.length - 0.22 * much).max(n.length * 0.7) }
            }
        }
        // The breath behind the line: it opens, and lets go at the end.
        let m = much as f32;
        let mut points = vec![(a, -2.5 * m)];
        let top_at = notes[groups[peak].start].start + 0.35 * notes[groups[peak].start].length;
        points.push((top_at, 1.2 * m));
        for i in ph.clone().filter(|&i| i != peak && notes[groups[i].start].length >= 2.8) {
            let n = &notes[groups[i].start];
            points.extend([(n.start + 0.02, -1.5 * m), (n.start + 0.45 * n.length, 0.8 * m)]);
        }
        points.push((b, if which + 1 == phrases.len() { -7.0 } else { -4.5 } * m));
        points.sort_by(|x, y| x.0.total_cmp(&y.0));
        for p in points { if swell.last().is_none_or(|l| p.0 > l.0 + 0.01) { swell.push(p) } }
    }
    if much > 0.0 { swell } else { vec![] }
}

fn strokes(notes: &mut [Note], groups: &[std::ops::Range<usize>], how: Player, much: f64, bar: f64, c: &mut Chance, done: &mut Played) {
    let bar = if bar > 0.0 { bar } else { 4.0 };
    let (mut light, mut same) = (false, 0);
    for (i, g) in groups.iter().enumerate() {
        let at = notes[g.start].start.rem_euclid(bar);
        let near = |x: f64| (at - x).abs() < 0.06 || (at - x - bar).abs() < 0.06;
        let place = if near(0.0) { 9.0 } else if near(bar / 2.0) { 3.0 } else if (at - at.round()).abs() < 0.06 { -1.0 } else { -9.0 };
        let gap = if i > 0 { notes[g.start].start - notes[groups[i - 1].start].start } else { 9.0 };
        // Hands take turns when it goes quickly, and one is lighter.
        light = gap < 0.8 && !light;
        same = if i > 0 && notes[g.start].pitch == notes[groups[i - 1].start].pitch && gap < 1.6 { same + 1 } else { 0 };
        let quiet = place < 0.0 && c.hit(0.13 * much);
        let by = much * (place + if light { -6.0 } else { 0.0 } - 3.0 * (same as f64).min(3.0) + 8.0 * c.around() - if quiet { 15.0 } else { 0.0 });
        let late = if how == Player::Struck { 0.008 } else { 0.014 } * c.around() * much;
        let roll = if how == Player::Plucked && g.len() > 2 { c.between(0.012, 0.04) * much } else { 0.0 };
        let down = c.hit(0.2);
        done.rolled += (roll > 0.0) as usize;
        let n = g.len();
        for (k, x) in notes[g.clone()].iter_mut().enumerate() {
            let turn = if down { n - 1 - k } else { k } as f64;
            louder(x, by + if n > 1 { 3.0 * much * c.around() } else { 0.0 });
            let late = late + roll * turn;
            x.start += late;
            x.length = (x.length - late.max(0.0)).max(0.05);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tune() -> Vec<Note> {
        [(0.0, 1.5, 74), (1.5, 0.5, 79), (2.0, 2.0, 81), (5.0, 1.5, 74), (6.5, 0.5, 79), (7.0, 2.0, 84), (10.0, 1.0, 81), (11.0, 3.0, 74)].map(|(s, l, p)| {
            let mut n = Note::new(s, l, p, 84);
            if l >= 1.5 { (n.bend.from, n.bend.slide) = (-2.0, 0.22) }
            n
        }).to_vec()
    }

    #[test]
    fn a_line_breathes() {
        let (before, mut l) = (tune(), tune());
        let (d, swell) = perform(&mut l, Player::Wind, 0.7, 4.0, 5).unwrap();
        assert_eq!(l.iter().map(|n| n.pitch).collect::<Vec<_>>(), before.iter().map(|n| n.pitch).collect::<Vec<_>>());
        assert_eq!(d.phrases, 3);
        assert!(d.loudest - d.softest >= 14, "{}", d.words());
        // The highest note leads its phrase, the little one before it is light.
        assert!(l[5].velocity > l[4].velocity + 5 && l[5].velocity > l[3].velocity);
        let mut slides: Vec<i32> = l.iter().filter(|n| n.bend.from.abs() >= 0.4).map(|n| (n.bend.from * 100.0) as i32).collect();
        let all = slides.len();
        slides.sort();
        slides.dedup();
        assert!(all >= 4 && slides.len() == all, "no two slides alike: {slides:?}");
        assert!(l[1].bend.vibrato == 0.0 && l[7].bend.vibrato > l[0].bend.vibrato * 0.7 && l[7].bend.delay > 0.7);
        let carried = |much| (0..40).map(|s| { let mut l = tune(); perform(&mut l, Player::Wind, much, 4.0, s).unwrap().0.carried }).sum::<usize>();
        assert!(carried(1.0) > carried(0.3) && carried(0.3) > 0 && !l[0].bend.joined && !l[3].bend.joined, "never across a breath");
        assert!(l.windows(2).all(|w| w[0].end() <= w[1].start + 0.05), "one voice stays one voice");
        // Long notes open and let go, but not where the next one goes on from them.
        assert!(l.iter().zip(l.iter().skip(1)).all(|(a, b)| a.length < 1.1 || (a.bend.swell > 0.0) != b.bend.joined) && l[7].bend.swell > 1.5);
        assert!(swell.windows(2).all(|w| w[0].0 < w[1].0) && swell.last().unwrap().1 < -3.0);
        let mut again = tune();
        perform(&mut again, Player::Wind, 0.7, 4.0, 5).unwrap();
        assert_eq!(l, again, "the same seed plays the same");
    }

    #[test]
    fn nothing_changes_at_zero() {
        for (how, _) in PLAYERS {
            let mut l = tune();
            let (_, swell) = perform(&mut l, how, 0.0, 4.0, 1).unwrap();
            assert!(l == tune() && swell.is_empty(), "{how:?}");
        }
        assert!(perform(&mut [], Player::Wind, 1.0, 4.0, 1).is_ok() && perform(&mut tune(), Player::Wind, 9.0, 4.0, 1).is_err());
    }

    #[test]
    fn strokes_differ_and_chords_roll() {
        let mut l: Vec<Note> = (0..16).map(|i| Note::new(i as f64 * 0.5, 0.5, 60 + (i % 4) as u8 * 3, 85)).collect();
        l.extend([60, 67, 72, 76].map(|p| Note::new(8.0, 2.0, p, 85)));
        let (d, _) = perform(&mut l, Player::Plucked, 0.7, 4.0, 3).unwrap();
        assert!(d.rolled == 1 && d.loudest - d.softest > 18, "{}", d.words());
        let mean = |f: &dyn Fn(f64) -> bool| { let x: Vec<f64> = l.iter().filter(|n| n.start < 7.9 && f(n.start)).map(|n| n.velocity as f64).collect(); x.iter().sum::<f64>() / x.len() as f64 };
        assert!(mean(&|s| (s + 0.1).fract() < 0.2) > mean(&|s| (s + 0.1).fract() > 0.4) + 4.0, "the beat is stronger than what lies between");
        assert!(l.iter().filter(|n| n.start > 7.9).map(|n| n.start).fold(0.0, f64::max) > 8.02);
    }

    #[test]
    fn players_are_known_by_name() {
        for (n, p) in [("Shakuhachi", Player::Wind), ("Flute", Player::Wind), ("Orchestral chimes", Player::Struck), ("Swaying mallets", Player::Struck), ("Bassoon", Player::Wind), ("Trembling strings", Player::Bowed), ("Tubular bells", Player::Struck), ("Koto", Player::Plucked), ("Great drum", Player::Struck), ("Violins, low", Player::Bowed), ("Voices", Player::Wind)] { assert_eq!(Player::of(n), p, "{n}") }
    }
}
