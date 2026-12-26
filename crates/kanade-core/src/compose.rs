//! Help with writing music: chords that could come next, chords for a melody, and things worth a second look.

use crate::theory::{self, Chord, Key, Scale, note_name};
use crate::{Id, Note, Result, fail};

/// Chord rows that are known to work: mood, name, whether for minor keys, and the row in C or C minor.
const ROWS: [(&str, &str, bool, &str); 28] = [
    ("Happy", "The pop song", false, "C G Am F"),
    ("Happy", "Three-chord dance", false, "C F G F"),
    ("Happy", "Village morning", false, "C Am F G"),
    ("Hopeful", "Lifting off", false, "F G Am C"),
    ("Hopeful", "After the rain", false, "Am F C G"),
    ("Hopeful", "Light at the end", true, "Ab Bb Cm Eb"),
    ("Longing", "The royal road of Japanese songs", false, "Fmaj7 G7 Em7 Am7"),
    ("Longing", "Just the two", false, "Fmaj7 E7 Am7 C7"),
    ("Longing", "Falling leaves", true, "Cm Bb Ab Gm"),
    ("Calm", "Floating", false, "Cmaj7 Fmaj7"),
    ("Calm", "Slow river", false, "C Em F C"),
    ("Calm", "Open field", true, "Cm7 Fm7 Bbsus4 Ebmaj7"),
    ("Sad", "Farewell", true, "Cm Fm Ab G"),
    ("Sad", "Alone", true, "Cm Eb Bb Fm"),
    ("Sad", "Old photograph", false, "C G/B Am Fm"),
    ("Heroic", "Rise", true, "Cm Ab Eb Bb"),
    ("Heroic", "Victory", false, "Ab Bb C C"),
    ("Heroic", "The march", true, "Cm Bb Ab Bb"),
    ("Dark", "Something is wrong", true, "Cm Db Cm Bbm"),
    ("Dark", "Deep cave", true, "Cm Ab Fm Cm"),
    ("Dark", "The curse", true, "Cm F#dim Fm G"),
    ("Battle", "Charge", true, "Cm Cm Ab Bb"),
    ("Battle", "Down the stairs", true, "Cm Bb Ab G"),
    ("Battle", "Boss with two faces", true, "Cm Ebm Ab G"),
    ("Mystery", "Between worlds", true, "Cm F Cm F"),
    ("Mystery", "The door opens", false, "C D C D"),
    ("Mystery", "Moonlit shrine", true, "Csus2 Absus2 Fm7 Gm7"),
    ("Mystery", "Dream", false, "C Ab Fmaj7 Bb"),
];

pub fn moods() -> Vec<&'static str> {
    let mut out: Vec<&str> = vec![];
    ROWS.iter().for_each(|r| if !out.contains(&r.0) { out.push(r.0) });
    out
}

pub fn is_minor(key: Key) -> bool {
    // Some Japanese scales have neither third; a low sixth or second makes them dark.
    let s = key.scale.steps();
    !s.contains(&4) && (s.contains(&3) || s.contains(&8) || s.contains(&1))
}

/// For every step of one scale the step of another that takes its place. Steps that differ stay different as long
/// as the other scale has enough of them, so that a melody keeps its shape.
fn matched(old: &[u8], new: &[u8]) -> Vec<u8> {
    let far = |a: u8, b: u8| a.abs_diff(b) as u32;
    if old.len() > new.len() { return old.iter().map(|a| *new.iter().min_by_key(|b| far(*a, **b)).unwrap_or(a)).collect() }
    let choices = (0u32..1 << new.len()).filter(|m| m & 1 == 1 && m.count_ones() as usize == old.len()).map(|m| new.iter().enumerate().filter(|x| m >> x.0 & 1 == 1).map(|x| *x.1).collect::<Vec<u8>>());
    choices.min_by_key(|c| old.iter().zip(c).map(|(a, b)| far(*a, *b)).sum::<u32>()).unwrap_or_else(|| old.to_vec())
}

/// Moves notes from one key to another, up or down by whichever is nearer. Unless the scale is kept, notes of the
/// old scale become those of the new one: a melody in minor turns major. Notes outside of the scale only move.
pub fn fit(notes: &mut [Note], from: Key, to: Key, keep_scale: bool) {
    let by = (to.root as i32 - from.root as i32 + 6).rem_euclid(12) - 6;
    let old = from.scale.steps();
    let new = matched(old, to.scale.steps());
    for n in notes {
        let up = n.pitch as i32 - from.root as i32;
        let (octave, step) = (up.div_euclid(12), up.rem_euclid(12));
        let step = old.iter().position(|s| *s as i32 == step).filter(|_| !keep_scale).map_or(step, |i| new[i] as i32);
        n.pitch = (from.root as i32 + by + octave * 12 + step).clamp(0, 127) as u8;
    }
}

/// A scale with seven notes, which chords can be built from.
fn full(key: Key) -> Key {
    if key.scale.steps().len() == 7 { key } else { Key { root: key.root, scale: if is_minor(key) { Scale::Minor } else { Scale::Major } } }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub mood: &'static str,
    pub name: &'static str,
    pub chords: Vec<Chord>,
}

/// Chord rows in this key. Those of the other kind, major or minor, are moved to the related key, which has the same notes.
pub fn rows(key: Key, mood: Option<&str>) -> Vec<Row> {
    let minor = is_minor(key);
    let wanted = |m: &str| mood.is_none_or(|w| w.eq_ignore_ascii_case(m));
    let mut out: Vec<(bool, Row)> = ROWS.iter().filter(|r| wanted(r.0)).filter_map(|&(mood, name, low, text)| {
        let by = key.root + match (low, minor) { (true, false) => 9, (false, true) => 3, _ => 0 };
        let chords = text.split(' ').map(|c| Chord::parse(c).map(|c| c.moved(by))).collect::<Result<Vec<_>>>().ok()?;
        Some((low != minor, Row { mood, name, chords }))
    }).collect();
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

/// The chord on each of the seven steps of the key.
pub fn own_chords(key: Key) -> Vec<Chord> {
    let steps = full(key).scale.steps();
    (0..steps.len()).filter_map(|i| {
        let at = |k: usize| steps[(i + k) % 7] + if i + k >= 7 { 12 } else { 0 } - steps[i];
        let kind = match (at(2), at(4)) { (4, 7) => "", (3, 7) => "m", (3, 6) => "dim", (4, 8) => "aug", _ => return None };
        Chord::parse(&format!("C{kind}")).ok().map(|c| c.moved(key.root + steps[i]))
    }).collect()
}

/// Which steps tend to follow which, best first, and what the move feels like.
const MOVES: [&[(usize, &str)]; 7] = [
    &[(3, "opens up"), (5, "turns inward"), (4, "asks a question"), (1, "sets out gently")],
    &[(4, "builds tension"), (6, "leans forward"), (3, "stays soft")],
    &[(5, "sinks softly"), (3, "lifts")],
    &[(4, "builds tension"), (0, "comes home gently"), (1, "wanders on"), (5, "darkens")],
    &[(0, "comes home"), (5, "surprises instead of coming home"), (3, "steps back")],
    &[(3, "opens up"), (1, "wanders on"), (4, "builds tension"), (2, "floats")],
    &[(0, "comes home"), (2, "moves on"), (5, "steps down")],
];

/// Chords that could follow, best first, each with what the step feels like.
pub fn next(key: Key, before: &[Chord]) -> Vec<(Chord, String)> {
    let own = own_chords(key);
    let Some(last) = before.last() else { return own.first().map(|c| (*c, "where most songs begin".to_owned())).into_iter().chain([3, 5].iter().filter_map(|i| Some((*own.get(*i)?, "begins away from home".to_owned())))).collect() };
    let Some(i) = own.iter().position(|c| c.root == last.root) else {
        // A borrowed chord wants to go back into the key.
        return [(0, "comes home"), (4, "builds tension"), (3, "opens up")].iter().filter_map(|(i, t)| Some((*own.get(*i)?, (*t).to_owned()))).collect();
    };
    let mut out: Vec<(Chord, String)> = MOVES[i].iter().filter_map(|(k, t)| Some((*own.get(*k)?, (*t).to_owned()))).collect();
    if is_minor(key) {
        // The major chord on the fifth step pulls home much more strongly in minor.
        if i != 4 && let Ok(c) = Chord::parse("C") { out.insert(1.min(out.len()), (c.moved(key.root + 7), "pulls strongly towards home".into())) }
    } else if let Ok(c) = Chord::parse("Cm") {
        out.push((c.moved(key.root + 5), "a sudden shadow".into()));
    }
    // The same pair again and again is the one thing to avoid.
    if let [.., a, _] = before && let Some(k) = out.iter().position(|o| o.0.root == a.root) && out.len() > 2 {
        let x = out.remove(k);
        out.push(x);
    }
    out
}

/// One chord for each stretch of `grid` beats that suits the notes there and moves on naturally.
pub fn harmonize(notes: &[Note], key: Key, length: f64, grid: f64) -> Vec<Chord> {
    let own = own_chords(key);
    let count = (length / grid).ceil().clamp(0.0, 4096.0) as usize;
    if own.is_empty() || count == 0 { return vec![] }
    let fit = |c: &Chord, at: usize| -> f64 {
        let (a, b) = (at as f64 * grid, (at + 1) as f64 * grid);
        let (mut inside, mut all) = (0.0, 0.0);
        for n in notes {
            let time = (n.end().min(b) - n.start.max(a)).max(0.0);
            // The note that falls on the first beat decides most.
            let weight = time * if n.start <= a + 0.01 { 2.0 } else { 1.0 };
            all += weight;
            if c.classes().contains(&(n.pitch % 12)) { inside += weight }
        }
        if all > 0.0 { inside / all * 2.0 } else { 0.0 }
    };
    let step = |a: usize, b: usize| if a == b { -0.5 } else { MOVES[a.min(6)].iter().position(|m| m.0 == b).map_or(-0.35, |i| 0.3 - i as f64 * 0.08) };
    let first = |i: usize| if i == 0 { 0.4 } else { 0.0 };
    // The best way to reach each chord, bar by bar.
    let mut score: Vec<f64> = (0..own.len()).map(|i| fit(&own[i], 0) + first(i)).collect();
    let mut from: Vec<Vec<usize>> = vec![];
    for at in 1..count {
        let mut back = vec![];
        let new = (0..own.len()).map(|i| {
            let (k, s) = (0..own.len()).map(|k| (k, score[k] + step(k, i))).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
            back.push(k);
            s + fit(&own[i], at) + if at + 1 == count { first(i) } else { 0.0 }
        }).collect();
        score = new;
        from.push(back);
    }
    let mut i = (0..own.len()).max_by(|a, b| score[*a].total_cmp(&score[*b])).unwrap_or(0);
    let mut out = vec![own[i]];
    for back in from.iter().rev() {
        i = back[i];
        out.push(own[i]);
    }
    out.reverse();
    out
}

pub const STYLES: [(&str, &str); 11] = [
    ("held", "Long chords"), ("pulse", "Steady pulse"), ("offbeat", "Between the beats"), ("waltz", "Bass, then chords"),
    ("broken", "One note after another"), ("rocking", "Low, high, middle, high"), ("wave", "Wide waves, up and down"), ("roll", "Rolled upwards, then held"),
    ("shimmer", "Trembling, quickly repeated"), ("strum", "Strummed"), ("bass", "Only the bass"),
];

/// How a row of chords is played.
#[derive(Debug, Clone, PartialEq)]
pub struct Playing<'a> {
    /// One of [`STYLES`].
    pub style: &'a str,
    /// How long each chord lasts.
    pub beats: f64,
    /// Key the hand stays near.
    pub middle: u8,
    pub velocity: u8,
    /// Beats between notes that follow each other. Without it, what is usual for the style.
    pub every: Option<f64>,
    /// How many voices the chords have above the bass. Without it, as many as the chord has notes.
    pub voices: Option<usize>,
    /// Only this voice as a line of its own, 1 being the highest. Its notes go on where they do not change.
    pub voice: Option<usize>,
    /// The voices lie far apart, as in an orchestra, instead of under one hand.
    pub open: bool,
}

impl Default for Playing<'_> {
    fn default() -> Self {
        Self { style: "held", beats: 4.0, middle: 60, velocity: 90, every: None, voices: None, voice: None, open: false }
    }
}

/// Lays a row of chords out for voices, lowest first, so that each moves as little as possible.
pub fn lead(chords: &[Chord], voices: Option<usize>, middle: u8, open: bool) -> Vec<Vec<u8>> {
    let reach = if open { 17 } else { 11 };
    let window: Vec<u8> = (middle.saturating_sub(reach)..=middle.saturating_add(reach).min(127)).collect();
    let mut out: Vec<Vec<u8>> = vec![];
    for c in chords {
        let mut classes = c.classes();
        let n = voices.unwrap_or(classes.len().min(4)).clamp(1, 6);
        // With few voices the fifth goes first, as it says least.
        while classes.len() > n.max(1) { let at = if classes.len() > 2 { 2 } else { 1 }; classes.remove(at); }
        let keys: Vec<u8> = window.iter().copied().filter(|p| classes.contains(&(p % 12))).collect();
        let before = out.last().filter(|b| b.len() == n).cloned();
        let third = classes.get(1).copied();
        let cost = |w: &[u8]| -> f64 {
            let missing = classes.iter().filter(|k| !w.iter().any(|p| p % 12 == **k)).count() as f64 * 60.0;
            let centre = (w.iter().map(|p| *p as f64).sum::<f64>() / n as f64 - middle as f64).abs();
            let gaps: f64 = w.windows(2).map(|g| { let g = g[1] as f64 - g[0] as f64; if open { (4.0 - g).max(0.0) * 2.0 + (g - 12.0).max(0.0) * 2.0 } else { (g - 7.0).max(0.0) * 1.5 } }).sum();
            // A third that is doubled sticks out.
            let double = third.map_or(0.0, |k| (w.iter().filter(|p| **p % 12 == k).count() as f64 - 1.0).max(0.0) * 3.0);
            let Some(b) = &before else { return missing + centre * 1.5 + gaps + double };
            let steps: f64 = w.iter().zip(b).map(|(x, y)| { let d = (*x as f64 - *y as f64).abs(); d + (d - 4.0).max(0.0) * 1.5 }).sum();
            // Two voices that stay a fifth or an octave apart while both move melt into one.
            let mut same = 0.0;
            for i in 0..n { for k in i + 1..n { if w[i] != b[i] && w[k] as i32 - w[i] as i32 == b[k] as i32 - b[i] as i32 && matches!((w[k] - w[i]) % 12, 0 | 7) { same += 4.0 } } }
            missing + steps + same + gaps + double + (centre - 3.0).max(0.0) * 1.2
        };
        let mut best: (f64, Vec<u8>) = (f64::INFINITY, vec![]);
        // All ways to choose that many keys, in rising order.
        let mut at: Vec<usize> = (0..n).collect();
        while n <= keys.len() {
            let w: Vec<u8> = at.iter().map(|i| keys[*i]).collect();
            let x = cost(&w);
            if x < best.0 { best = (x, w) }
            let Some(i) = (0..n).rev().find(|i| at[*i] < keys.len() - n + i) else { break };
            at[i] += 1;
            for k in i + 1..n { at[k] = at[k - 1] + 1 }
        }
        out.push(best.1);
    }
    out
}

/// Notes that play a row of chords, moving each voice as little as possible.
pub fn play_chords(chords: &[Chord], how: &Playing) -> Result<Vec<Note>> {
    let &Playing { style, beats, middle, velocity, .. } = how;
    if !(0.25..=64.0).contains(&beats) { return fail("A chord lasts between 0.25 and 64 beats") }
    if !STYLES.iter().any(|s| s.0 == style) { return fail(format!("There is no style \"{style}\". There are: {}", STYLES.map(|s| s.0).join(", "))) }
    if how.every.is_some_and(|e| !(0.05..=16.0).contains(&e)) { return fail("Notes follow each other after 0.05 to 16 beats") }
    if how.voices.is_some_and(|v| !(1..=6).contains(&v)) { return fail("There can be 1 to 6 voices") }
    let hands = lead(chords, how.voices, middle, how.open);
    let mut out: Vec<Note> = vec![];
    if let Some(v) = how.voice {
        let most = hands.iter().map(Vec::len).max().unwrap_or(0);
        if v == 0 || v > most { return fail(format!("There is no voice {v}. The highest is 1, the lowest {most}")) }
        if hands.iter().any(|h| h.len() < v) { return fail("Not every chord has that many notes. Give `voices`, so that all have the same") }
        for (i, h) in hands.iter().enumerate() {
            let (at, pitch) = (i as f64 * beats, h[h.len() - v]);
            match out.last_mut() { Some(l) if l.pitch == pitch => l.length += beats, _ => out.push(Note::new(at, beats, pitch, velocity)) }
        }
        return Ok(out);
    }
    let mut add = |start: f64, length: f64, pitch: u8, velocity: u8| if length > 0.01 { out.push(Note::new(start, length, pitch.min(127), velocity)) };
    for (i, (c, hand)) in chords.iter().zip(&hands).enumerate() {
        let at = i as f64 * beats;
        let low = middle.saturating_sub(12).max(12);
        let bass = { let b = c.bass.unwrap_or(c.root); low - 12 + (b + 144 - (low - 12)) % 12 };
        let soft = (velocity as f64 * 0.8).max(1.0) as u8;
        // The places of notes that follow each other, and how long each has.
        let places = |usual: f64| { let e = how.every.unwrap_or(usual); let n = ((beats / e + 1e-6).floor() as usize).max(1); (0..n).map(move |k| (k, k as f64 * e, e.min(beats - k as f64 * e))) };
        let all: Vec<u8> = std::iter::once(bass).chain(hand.iter().copied()).collect();
        let run = |order: &[u8], usual: f64, add: &mut dyn FnMut(f64, f64, u8, u8)| for (k, t, l) in places(usual) { add(at + t, l, order[k % order.len()], if k % 4 == 0 { velocity } else { soft }) };
        match style {
            "bass" => add(at, beats, bass, velocity),
            "pulse" => {
                add(at, beats, bass, velocity);
                for (k, t, l) in places(1.0) { hand.iter().for_each(|p| add(at + t, l * 0.5, *p, if k == 0 { velocity } else { soft })) }
            }
            "offbeat" => {
                add(at, beats, bass, velocity);
                for (_, t, l) in places(1.0) { hand.iter().for_each(|p| add(at + t + l * 0.5, l * 0.4, *p, soft)) }
            }
            "waltz" => for (k, t, l) in places(1.0) {
                if k == 0 { add(at, l, bass, velocity) } else { hand.iter().for_each(|p| add(at + t, l * 0.7, *p, soft)) }
            },
            "broken" => {
                add(at, beats, bass, velocity);
                let up: Vec<u8> = hand.iter().copied().chain([hand.first().map_or(60, |p| p.saturating_add(12))]).collect();
                let order: Vec<u8> = up.iter().copied().chain(up.iter().rev().skip(1).take(up.len().saturating_sub(2)).copied()).collect();
                run(&order, 0.5, &mut add);
            }
            "rocking" => {
                add(at, beats, bass, velocity);
                let (first, last) = (hand.first().copied().unwrap_or(60), hand.last().copied().unwrap_or(60));
                run(&[first, last, hand.get(1).copied().unwrap_or(first), last], 0.5, &mut add);
            }
            "wave" => {
                // From the bass over two octaves and back.
                let up: Vec<u8> = all.iter().copied().chain(hand.iter().map(|p| p.saturating_add(12)).filter(|p| Some(p) != hand.last().as_ref().copied())).collect();
                let order: Vec<u8> = up.iter().copied().chain(up.iter().rev().skip(1).take(up.len().saturating_sub(2)).copied()).collect();
                run(&order, 0.5, &mut add);
            }
            "shimmer" => for (k, t, l) in places(0.25) { hand.iter().for_each(|p| add(at + t, l, *p, if k % 4 == 0 { soft } else { (soft as f64 * 0.85) as u8 })) },
            "strum" | "roll" => {
                // A roll takes its time and reaches an octave higher.
                let e = how.every.unwrap_or(if style == "roll" { 0.125 } else { 0.04 }).min(beats / 10.0);
                let more: Vec<u8> = if style == "roll" { hand.iter().map(|p| p.saturating_add(12)).collect() } else { vec![] };
                all.iter().chain(&more).enumerate().for_each(|(k, p)| add(at + k as f64 * e, beats - k as f64 * e, *p, velocity));
            }
            _ => all.iter().for_each(|p| add(at, beats, *p, velocity)),
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
pub struct Advice {
    pub beat: f64,
    pub text: String,
    /// Notes it is about, with their tracks.
    pub notes: Vec<(Id, Note)>,
    /// Only a matter of taste, as opposed to something that probably sounds wrong.
    pub taste: bool,
}

/// Things a teacher might point out. `length` is that of the passage, `bpm` its tempo.
pub fn look_over(all: &[(Id, Note)], key: Option<Key>, length: f64, bar: f64, bpm: f64) -> Vec<Advice> {
    let mut out = vec![];
    let notes: Vec<Note> = all.iter().map(|n| n.1).collect();
    let notes = &notes[..];
    let key = key.or_else(|| theory::guess_keys(notes).first().map(|k| k.0));
    let flats = key.is_some_and(|k| k.flats());
    let spans = theory::chords(notes, length, bar);
    if let Some(k) = key {
        for (t, n) in all.iter().filter(|n| !k.contains(n.1.pitch)) {
            // Part of the chord of the moment: borrowed on purpose.
            let meant = spans.iter().any(|s| s.start <= n.start && n.start < s.end && s.chord.is_some_and(|c| c.classes().contains(&(n.pitch % 12)))) && notes.iter().filter(|m| m.start < n.end() && m.end() > n.start).count() > 2;
            let near: Vec<String> = [-1i32, 1].iter().filter_map(|d| u8::try_from(n.pitch as i32 + d).ok()).filter(|p| *p < 128 && k.contains(*p)).map(|p| note_name(p, flats)).collect();
            let text = format!("{} is outside {}", note_name(n.pitch, flats), k.name());
            out.push(Advice { beat: n.start, text: if meant { format!("{text}, though it fits its chord") } else if near.is_empty() { text } else { format!("{text}. Closest inside: {}", near.join(" or ")) }, notes: vec![(*t, *n)], taste: meant });
        }
    }
    for (beat, text) in theory::clashes(notes, &spans, flats) {
        let there = all.iter().filter(|n| n.1.start <= beat + 0.01 && n.1.end() > beat + 0.01).copied().collect();
        out.push(Advice { beat, text: format!("Clash: {text}"), notes: there, taste: false });
    }
    // Melodies, one instrument at a time.
    let mut tracks: Vec<Id> = all.iter().map(|n| n.0).collect();
    tracks.sort();
    tracks.dedup();
    for c in tracks {
        let mut line: Vec<Note> = all.iter().filter(|n| n.0 == c).map(|n| n.1).collect();
        line.sort_by(|a, b| a.start.total_cmp(&b.start));
        let alone = line.windows(2).filter(|w| w[1].start - w[0].start > 0.02).count() * 10 >= line.len().saturating_sub(1) * 9;
        if !alone || line.len() < 8 { continue }
        let leaps: Vec<&[Note]> = line.windows(2).filter(|w| (w[1].pitch as i32 - w[0].pitch as i32).abs() > 12).collect();
        if let Some(w) = leaps.first() {
            out.push(Advice { beat: w[1].start, text: format!("{} jump of more than an octave; hard to sing along", if leaps.len() == 1 { "A".into() } else { format!("{} times a", leaps.len()) }), notes: w.iter().map(|n| (c, *n)).collect(), taste: true });
        }
        let seconds = 60.0 / bpm.max(1.0);
        let short = line.iter().filter(|n| n.length * seconds < 0.2).count();
        if short * 2 > line.len() {
            out.push(Advice { beat: 0.0, text: "Most notes are very short. Let some of them last, so the melody can be followed".into(), notes: vec![], taste: true });
        }
        let mut quiet = 0f64;
        let mut until = line[0].end();
        for n in &line[1..] { quiet = quiet.max(n.start - until); until = until.max(n.end()) }
        if quiet < 0.45 && length >= bar * 4.0 && line.len() as f64 > length / 2.0 {
            out.push(Advice { beat: 0.0, text: "The melody never breathes. A short rest every few bars gives it shape".into(), notes: vec![], taste: true });
        }
        let (lo, hi) = line.iter().fold((127, 0), |m, n| (n.pitch.min(m.0), n.pitch.max(m.1)));
        if hi - lo < 5 { out.push(Advice { beat: 0.0, text: format!("All notes lie between {} and {}. A higher point somewhere would give it a goal", note_name(lo, flats), note_name(hi, flats)), notes: vec![], taste: true }) }
        if line.iter().all(|n| n.velocity == line[0].velocity) { out.push(Advice { beat: 0.0, text: "Every note is equally strong. Small differences sound more alive".into(), notes: vec![], taste: true }) }
    }
    out.sort_by(|a, b| (a.taste, a.beat).partial_cmp(&(b.taste, b.beat)).unwrap_or(std::cmp::Ordering::Equal));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(t: &str) -> Key {
        Key::parse(t).unwrap()
    }
    fn names(c: &[Chord]) -> String {
        c.iter().map(|c| c.name(true)).collect::<Vec<_>>().join(" ")
    }
    fn tune(p: &[u8]) -> Vec<Note> {
        p.iter().enumerate().map(|(i, p)| Note::new(i as f64, 1.0, *p, 90)).collect()
    }

    #[test]
    fn chords_belong_to_their_key() {
        assert_eq!(names(&own_chords(key("C major"))), "C Dm Em F G Am Bdim");
        assert_eq!(names(&own_chords(key("D minor"))), "Dm Edim F Gm Am Bb C");
        for k in ["C major", "D minor", "F# minor", "Eb major"].map(key) {
            for r in rows(k, None) {
                let odd = r.chords.iter().filter(|c| !k.contains(c.root)).count();
                assert!(odd <= 2, "{} in {}: {}", r.name, k.name(), names(&r.chords));
            }
        }
        assert_eq!(names(&rows(key("D minor"), Some("heroic"))[0].chords), "Dm Bb F C");
    }

    #[test]
    fn melodies_fit_other_keys() {
        let play = |list: &[u8], a: &str, b: &str, keep| {
            let mut n: Vec<Note> = list.iter().map(|p| Note::new(0.0, 1.0, *p, 90)).collect();
            fit(&mut n, key(a), key(b), keep);
            n.iter().map(|n| n.pitch).collect::<Vec<_>>()
        };
        assert_eq!(play(&[62, 65, 69, 70], "D minor", "F major", false), [65, 69, 72, 74]);
        assert_eq!(play(&[62, 65, 69, 70], "D minor", "C minor", true), [60, 63, 67, 68]);
        // A short scale stays as varied as it was.
        assert_eq!(play(&[62, 63, 67, 69, 70, 74], "D in", "D major", false), [62, 64, 67, 69, 71, 74]);
        // There and back within one key, for all scales that have as many notes.
        for (a, b) in Scale::ALL.iter().flat_map(|a| Scale::ALL.map(|b| (*a, b))).filter(|(a, b)| a.steps().len() == b.steps().len()) {
            let (a, b) = (Key { root: 4, scale: a }, Key { root: 4, scale: b });
            let mut n: Vec<Note> = (40..90).filter(|p| a.contains(*p)).map(|p| Note::new(0.0, 1.0, p, 90)).collect();
            let old = n.clone();
            fit(&mut n, a, b, false);
            assert!(n.iter().all(|x| b.contains(x.pitch)));
            fit(&mut n, b, a, false);
            assert_eq!(n, old);
        }
    }

    #[test]
    fn something_sensible_follows() {
        let c = |t| Chord::parse(t).unwrap();
        assert_eq!(next(key("C major"), &[c("G")])[0].0, c("C"));
        assert!(next(key("A minor"), &[c("Am")]).iter().any(|x| x.0 == c("E")));
        assert!(!next(key("C major"), &[c("Db")]).is_empty() && !next(key("C major"), &[]).is_empty());
    }

    #[test]
    fn a_melody_finds_its_chords() {
        let m = tune(&[60, 64, 67, 64, 65, 69, 72, 69, 67, 71, 74, 71, 72, 67, 64, 60]);
        assert_eq!(names(&harmonize(&m, key("C major"), 16.0, 4.0)), "C F G C");
        assert!(harmonize(&[], key("C major"), 0.0, 4.0).is_empty());
    }

    #[test]
    fn played_chords_hold_their_notes_and_stay_close() {
        let row: Vec<Chord> = ["Am", "F", "C", "G7"].map(|c| Chord::parse(c).unwrap()).to_vec();
        for (s, _) in STYLES {
            let how = Playing { style: s, middle: 62, ..Default::default() };
            let n = play_chords(&row, &how).unwrap();
            assert!(n.iter().all(|n| n.end() <= 16.001 && row[(n.start / 4.0) as usize].classes().contains(&(n.pitch % 12))), "{s}");
        }
        let held = play_chords(&row, &Playing { middle: 62, ..Default::default() }).unwrap();
        assert!(held.iter().filter(|n| n.pitch > 50).all(|n| (50..=78).contains(&n.pitch)), "{held:?}");
        assert!(play_chords(&row, &Playing { style: "loud", ..Default::default() }).is_err());
    }

    #[test]
    fn voices_move_by_small_steps() {
        let row: Vec<Chord> = ["Dm", "Bb", "F", "C", "Gm", "A7", "Dm", "Bb", "C", "Dm"].map(|c| Chord::parse(c).unwrap()).to_vec();
        for (voices, open, most) in [(3, false, 2.6), (4, false, 2.6), (4, true, 3.0), (5, true, 3.0)] {
            let l = lead(&row, Some(voices), 62, open);
            for (c, w) in row.iter().zip(&l) {
                assert!(w.len() == voices && w.windows(2).all(|g| g[0] < g[1]), "{w:?}");
                assert!(w.iter().all(|p| c.classes().contains(&(p % 12))), "{w:?}");
                // The tones that make the chord what it is are all there.
                assert!(c.classes().iter().take(2).all(|k| w.iter().any(|p| p % 12 == *k)), "{w:?}");
            }
            let steps: Vec<i32> = l.windows(2).flat_map(|w| w[0].iter().zip(&w[1]).map(|(a, b)| (*a as i32 - *b as i32).abs()).collect::<Vec<_>>()).collect();
            let mean = steps.iter().sum::<i32>() as f64 / steps.len() as f64;
            assert!(mean < most && steps.iter().all(|s| *s <= 9), "{voices} {open}: {mean} {l:?}");
            if open { assert!(l.iter().all(|w| w[voices - 1] - w[0] >= 12), "{l:?}") }
        }
        // Each voice as a line of its own; together they are the chords.
        let how = Playing { voices: Some(4), open: true, middle: 62, ..Default::default() };
        let hands = lead(&row, Some(4), 62, true);
        for v in 1..=4 {
            let line = play_chords(&row, &Playing { voice: Some(v), ..how.clone() }).unwrap();
            assert!((line.iter().map(|n| n.length).sum::<f64>() - 40.0).abs() < 1e-9);
            for (i, h) in hands.iter().enumerate() { let at = i as f64 * 4.0; assert_eq!(line.iter().find(|n| n.start <= at && n.end() > at).unwrap().pitch, h[4 - v]) }
        }
        assert!(play_chords(&row, &Playing { voice: Some(5), ..how.clone() }).is_err() && play_chords(&row, &Playing { voices: Some(9), ..how }).is_err());
        // Any chord anywhere can be laid out.
        for m in [24, 40, 100, 108] { assert!(lead(&row, None, m, false).iter().all(|w| w.len() >= 3), "{m}") }
    }

    #[test]
    fn styles_keep_the_pace_they_are_given() {
        let row = [Chord::parse("Dm").unwrap()];
        let starts = |style, every| { let mut l: Vec<f64> = play_chords(&row, &Playing { style, every, ..Default::default() }).unwrap().iter().map(|n| n.start).collect(); l.sort_by(f64::total_cmp); l.dedup(); l };
        assert_eq!(starts("broken", Some(1.0)), [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(starts("offbeat", None), [0.0, 0.5, 1.5, 2.5, 3.5]);
        assert_eq!(starts("waltz", Some(1.0)).len(), 4);
        assert_eq!(starts("shimmer", None).len(), 16);
        assert!(starts("roll", None).len() == 7);
    }

    #[test]
    fn a_wrong_note_is_found() {
        let mut m: Vec<(Id, Note)> = tune(&[62, 65, 69, 67, 65, 64, 62, 60, 62, 65, 69, 70, 69, 67, 65, 62]).into_iter().map(|n| (1, n)).collect();
        assert!(look_over(&m, Some(key("D minor")), 16.0, 4.0, 90.0).iter().all(|a| a.taste));
        m[4].1.pitch = 66;
        let a = look_over(&m, Some(key("D minor")), 16.0, 4.0, 90.0);
        assert!(!a[0].taste && a[0].text.contains("outside") && a[0].text.contains("F4 or G4"), "{a:?}");
    }
}