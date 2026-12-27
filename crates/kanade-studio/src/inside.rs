//! What a held note is made of: how strong each overtone is, how much it moves, the noise between them, how loudness runs,
//! and how that differs from a recording of the real thing. It finds what an ear notices but cannot name.

use std::f32::consts::TAU;
use std::fmt::Write;
use std::path::Path;

use kanade_core::{Id, Result, SongId, fail};
use kanade_engine::Sample;

use crate::Studio;
use crate::timbre::{Sound, Trial, study, turn_at};

pub const OVERTONES: usize = 24;
/// Between them: noise, dB below the strongest overtone.
const HOP: f32 = 0.02;

/// The regions of the `tone` node.
pub const BANDS: [(&str, f32, f32); 5] = [("deep", 60.0, 230.0), ("warm", 230.0, 620.0), ("middle", 620.0, 1600.0), ("clear", 1600.0, 4000.0), ("air", 4000.0, 14000.0)];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Overtone {
    /// dB below the strongest one.
    pub level: f32,
    /// How far it strays from an even course, in dB.
    pub moves: f32,
    /// What it loses each second, in dB.
    pub falls: f32,
    /// Noise just above it, dB below the strongest overtone.
    pub noise: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Inside {
    pub sound: Sound,
    pub overtones: Vec<Overtone>,
    /// How far each overtone stands out from its neighbours, in dB. With `turns` it is what listeners notice most when it is
    /// taken away (McAdams, Beauchamp and Meneguzzi 1999); small quick movements matter least.
    pub uneven: f32,
    /// How much the mixture of overtones changes while the note is held, in dB, apart from its loudness.
    pub turns: f32,
    /// dB below its loudest, fifty times a second from its beginning.
    pub course: Vec<f32>,
    /// dB in each of [`BANDS`], compared with the middle three together.
    pub bands: [f32; 5],
    /// Seconds from letting go until it is 30 dB softer.
    pub ends: f32,
}

fn mean(l: impl Iterator<Item = f32>) -> f32 {
    let (s, n) = l.fold((0.0, 0), |(s, n), x| (s + x, n + 1));
    if n == 0 { 0.0 } else { s / n as f32 }
}

/// Looks into one note. `held` tells how long the key was down, `asked` which key it was.
pub fn look(x: &[f32], rate: u32, held: Option<f32>, asked: Option<f32>) -> Option<Inside> {
    let sound = study(x, rate, held, asked)?;
    let r = rate as f32;
    let peak = x.iter().fold(0f32, |a, b| a.max(b.abs()));
    let x = &x[x.iter().position(|v| v.abs() > peak * 0.02)?..];
    let hop = (r * HOP) as usize;
    let mut course: Vec<f32> = x.chunks(hop).map(|p| 10.0 * (p.iter().map(|v| v * v).sum::<f32>() / p.len() as f32).max(1e-12).log10()).collect();
    let top = course.iter().copied().fold(-120f32, f32::max);
    course.iter_mut().for_each(|l| *l -= top);
    let end = held.map_or(course.len(), |h| (h / HOP) as usize).min(course.len());
    let there = course.get(end.saturating_sub(3)).copied().unwrap_or(-60.0);
    let ends = course[end..].iter().position(|l| *l < there - 30.0).unwrap_or(course.len() - end) as f32 * HOP;

    let (power, bin) = kanade_export::listen::spectrum(&x[..((end + 10) * hop).min(x.len())], rate);
    let band = |lo: f32, hi: f32| 10.0 * power.iter().skip((lo / bin) as usize).take(((hi - lo) / bin) as usize).sum::<f32>().max(1e-12).log10();
    let mut bands = BANDS.map(|(_, lo, hi)| band(lo, hi));
    let middle = (bands[1] + bands[2] + bands[3]) / 3.0;
    bands.iter_mut().for_each(|b| *b -= middle);

    let (mut overtones, mut uneven, mut turns) = (vec![], 0.0, 0.0);
    if let Some(key) = sound.note {
        let hz = 440.0 * 2f32.powf((key - 69.0) / 12.0);
        // Long enough to keep neighbours apart, short enough to follow vibrato.
        let size = ((8.0 * r / hz) as usize).clamp((r * 0.03) as usize, (r * 0.25) as usize);
        let from = ((sound.attack + 0.06) * r) as usize;
        let until = (end * hop).min(x.len()).min(from + (r * 2.0) as usize).saturating_sub(size + 1);
        let window: Vec<f32> = (0..size).map(|i| 0.5 - 0.5 * (i as f32 / size as f32 * TAU).cos()).collect();
        let mut rows: Vec<[Vec<f32>; 2]> = vec![Default::default(); OVERTONES];
        let mut now = hz;
        for at in (from..until).step_by(hop) {
            if let Some(p) = turn_at(x, at + size / 2, r / hz, r) { now = r / p }
            let part = &x[at..at + size];
            for (h, row) in rows.iter_mut().enumerate() {
                for (k, times) in [h as f32 + 1.0, h as f32 + 1.5].into_iter().enumerate() {
                    let f = now * times;
                    if f > (r * 0.45).min(16000.0) { continue }
                    // One turning pointer instead of many sines.
                    let (ds, dc) = (TAU * f / r).sin_cos();
                    let (mut c, mut s, mut a, mut b) = (1f32, 0f32, 0f32, 0f32);
                    for (v, w) in part.iter().zip(&window) {
                        a += v * w * c;
                        b += v * w * s;
                        (c, s) = (c * dc - s * ds, s * dc + c * ds);
                    }
                    row[k].push(10.0 * (a * a + b * b).max(1e-14).log10());
                }
            }
        }
        for [line, gap] in rows.iter().filter(|r| r[0].len() >= 8) {
            let n = line.len() as f32;
            let (m, t) = (mean(line.iter().copied()), (n - 1.0) / 2.0);
            let slope = line.iter().enumerate().map(|(i, v)| (i as f32 - t) * (v - m)).sum::<f32>() / line.iter().enumerate().map(|(i, _)| (i as f32 - t).powi(2)).sum::<f32>();
            let moves = mean(line.iter().enumerate().map(|(i, v)| (v - m - slope * (i as f32 - t)).powi(2))).sqrt();
            overtones.push(Overtone { level: m, moves, falls: -slope / HOP, noise: if gap.is_empty() { -99.0 } else { mean(gap.iter().copied()) } });
        }
        let top = overtones.iter().map(|o| o.level).fold(-200f32, f32::max);
        overtones.iter_mut().for_each(|o| { o.level -= top; o.noise -= top });
        let heard: Vec<usize> = (0..overtones.len()).filter(|i| overtones[*i].level > -40.0 && rows[*i][0].len() == rows[0][0].len()).collect();
        let level = |i: usize| overtones[i].level.max(-50.0);
        uneven = mean(heard.iter().filter(|i| **i > 0 && **i + 1 < overtones.len()).map(|&i| (level(i) - (level(i - 1) + level(i) + level(i + 1)) / 3.0).abs()));
        // Each moment brought to the same loudness, so that only the mixture is left.
        let loud: Vec<f32> = (0..rows[0][0].len()).map(|k| 10.0 * heard.iter().map(|i| 10f32.powf(rows[*i][0][k] / 10.0)).sum::<f32>().max(1e-14).log10()).collect();
        turns = mean(heard.iter().map(|i| {
            let l: Vec<f32> = rows[*i][0].iter().zip(&loud).map(|(v, l)| (v - l).max(-60.0)).collect();
            let m = mean(l.iter().copied());
            mean(l.iter().map(|v| (v - m).powi(2))).sqrt()
        }));
    }
    Some(Inside { sound, overtones, uneven, turns, course, bands, ends })
}

impl Inside {
    /// The numbers, for those who can read them.
    pub fn rows(&self) -> String {
        let mut t = String::new();
        if !self.overtones.is_empty() {
            let row = |f: &dyn Fn(&Overtone) -> f32| self.overtones.iter().take(16).map(|o| format!("{:.0}", f(o))).collect::<Vec<_>>().join(" ");
            let _ = writeln!(t, "Overtones 1 to {}, dB below the strongest: {}", self.overtones.len().min(16), row(&|o| o.level));
            let _ = writeln!(t, "How much each moves, dB: {}", self.overtones.iter().take(16).map(|o| format!("{:.1}", o.moves)).collect::<Vec<_>>().join(" "));
            let _ = writeln!(t, "What each loses a second, dB: {}", row(&|o| o.falls));
            let _ = writeln!(t, "Noise beside each, dB: {}", row(&|o| o.noise));
            let _ = writeln!(t, "Overtones stand out from their neighbours by {:.1} dB, and their mixture changes by {:.1} dB during the note", self.uneven, self.turns);
        }
        let _ = writeln!(t, "Loudness every tenth of a second, dB: {}", self.course.chunks(5).take(40).map(|c| format!("{:.0}", mean(c.iter().copied()).max(-90.0))).collect::<Vec<_>>().join(" "));
        let _ = write!(t, "Regions, dB: {}. Fades within {:.2} s after letting go", BANDS.iter().zip(self.bands).map(|(b, v)| format!("{} {v:+.0}", b.0)).collect::<Vec<_>>().join(", "), self.ends);
        t
    }
}

/// What makes `mine` differ from `real`, the most audible first, each with what to do about it.
pub fn differences(mine: &Inside, real: &Inside) -> Vec<(String, String)> {
    let mut l: Vec<(f32, String, String)> = vec![];
    let mut say = |weight: f32, x: String, todo: String| if weight >= 1.0 { l.push((weight, x, todo)) };
    let both = |f: &dyn Fn(&Overtone) -> f32, from: usize, to: usize| {
        let n = mine.overtones.len().min(real.overtones.len()).min(to);
        // What nobody hears in either does not count.
        let heard: Vec<usize> = (from..n).filter(|i| mine.overtones[*i].level.max(real.overtones[*i].level) > -45.0).collect();
        (heard.len() >= 2).then(|| (mean(heard.iter().map(|i| f(&mine.overtones[*i]))), mean(heard.iter().map(|i| f(&real.overtones[*i])))))
    };
    for (from, to, name) in [(1, 6, "The overtones 2 to 6"), (6, 16, "The high overtones (7 to 16)")] {
        if let Some((a, b)) = both(&|o| o.level.max(-60.0), from, to) {
            let d = a - b;
            say(d.abs() / 5.0, format!("{name} are {:.0} dB {}", d.abs(), if d < 0.0 { "weaker: it sounds duller, as a reed or a whistle would" } else { "stronger: it sounds sharper or buzzing" }),
                if d < 0.0 { "raise `bright`, open the filter, or lift `clear` and `air` in a tone node".into() } else { "lower `bright`, close the filter, or lower `middle` and `clear` in a tone node".into() });
        }
    }
    if mine.overtones.len() >= 6 && real.overtones.len() >= 6 {
        let (a, b) = (mine.uneven, real.uneven);
        say((a - b).abs() / 1.2, format!("Its overtones stand out from their neighbours by {a:.1} dB, those of the recording by {b:.1}: {}", if a < b { "too smooth a row, which sounds like a machine" } else { "too jagged" }),
            if a < b { "send it through a wooden body, or say where the string is plucked (`at`)".into() } else { "a smoother body, or a filter instead of it".into() });
        let (a, b) = (mine.turns, real.turns);
        say((a - b).abs() / 1.2, format!("The mixture of its overtones changes by {a:.1} dB during the note, that of the recording by {b:.1}: {}", if a < b { "its colour stays the same" } else { "its colour wanders too much" }),
            if a < b { "let an envelope or drift move the filter, the pressure or `bright` while the note sounds, and let high overtones die sooner".into() } else { "move the filter or the pressure less".into() });
    }
    if let Some((a, b)) = both(&|o| o.moves.min(12.0), 0, 12) && a.max(b) > 0.4 {
        let way = (a / b.max(0.1)).max(0.01).log2();
        say(way.abs() / 0.9, if way < 0.0 { format!("Its overtones move {:.1} dB, those of the recording {b:.1}: it stands still, which sounds electronic", a) } else { format!("Its overtones move {:.1} dB, those of the recording {b:.1}: it is restless", a) },
            if way < 0.0 { "let a drift node move pitch, pressure and vibrato a little, and send the string through a wooden body".into() } else { "less drift, vibrato or detuning".into() });
    }
    if let Some((a, b)) = both(&|o| o.noise.clamp(-80.0, 0.0), 0, 12) {
        let d = a - b;
        say(d.abs() / 7.0, format!("The noise between the overtones is {:.0} dB {}", d.abs(), if d < 0.0 { "softer: too clean, without breath, hair or fingers" } else { "louder: too much air or roughness" }),
            if d < 0.0 { "mix in filtered noise that follows the bow, the breath or the pluck".into() } else { "less noise, or less detuning".into() });
    }
    if let (Some((a, b)), Some((c, d))) = (both(&|o| o.falls, 0, 3), both(&|o| o.falls, 4, 14)) && (a > 4.0 || b > 4.0) {
        say((a - b).abs() / 8.0, format!("Its lowest tones lose {a:.0} dB a second, those of the recording {b:.0}"), if a > b { "let the string ring longer".into() } else { "a shorter `ring`".into() });
        let extra = (c - a) - (d - b);
        say(extra.abs() / 10.0, format!("Its high overtones die {} the recording's: {c:.0} against {d:.0} dB a second", if extra < 0.0 { "later than" } else { "sooner than" }),
            if extra < 0.0 { "make the pluck itself brighter, but the string duller (`bright`)".into() } else { "a higher `bright` on the string".into() });
    }
    let (a, b) = (mine.sound.attack, real.sound.attack);
    say((a - b).abs() / 0.05 * if a.min(b) < 0.1 { 1.0 } else { 0.4 }, format!("It begins {} ({:.0} ms against {:.0})", if a < b { "more suddenly" } else { "more slowly" }, a * 1000.0, b * 1000.0), if a < b { "a longer attack".into() } else { "a shorter attack, or a moment of noise at the beginning".into() });
    // How loudness runs, once both have begun.
    let n = mine.course.len().min(real.course.len()).min(150);
    if n > 20 {
        let run = |i: &Inside| { let c: Vec<f32> = i.course[..n].iter().map(|l| l.max(-50.0)).collect(); c.chunks(5).map(|c| mean(c.iter().copied())).collect::<Vec<_>>() };
        let (p, q) = (run(mine), run(real));
        if let Some((i, d)) = p.iter().zip(&q).map(|(a, b)| a - b).enumerate().skip(1).max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())) {
            say(d.abs() / 9.0, format!("After {:.1} s it is {:.0} dB {} in its course than the recording", i as f32 * 0.1, d.abs(), if d < 0.0 { "softer" } else { "louder" }), "look at the envelope and `ring`".into());
        }
    }
    if mine.ends * 2.0 < real.ends && real.ends > 0.25 {
        say(real.ends / mine.ends.max(0.05) / 2.0, format!("It stops {:.2} s after letting go, the recording rings for {:.2} s", mine.ends, real.ends), "a longer release, and a `room` around the instrument: dry sounds seem electronic".into());
    }
    let tone: Vec<(usize, f32)> = (0..5).map(|i| (i, (real.bands[i] - mine.bands[i]).clamp(-24.0, 24.0))).filter(|(i, d)| d.abs() >= 3.0 && real.bands[*i].max(mine.bands[*i]) > -35.0).collect();
    if let Some(most) = tone.iter().map(|t| t.1.abs()).max_by(f32::total_cmp) {
        say(most / 5.0, "Its tone balance differs".into(), format!("in a tone node: {}", tone.iter().map(|(i, d)| format!("{} {d:+.0}", BANDS[*i].0)).collect::<Vec<_>>().join(", ")));
    }
    l.sort_by(|a, b| b.0.total_cmp(&a.0));
    l.into_iter().map(|(_, a, b)| (a, b)).collect()
}

/// One note of an instrument beside a recording of the same key.
pub struct Beside {
    pub key: u8,
    pub mine: Inside,
    pub real: Inside,
    /// Both, as heard, with their rates.
    pub sounds: [(Vec<f32>, u32); 2],
}

/// Reads a part of a sound file as one channel.
pub fn read(path: &Path, from: Option<f64>, to: Option<f64>) -> Result<(Vec<f32>, u32)> {
    let s = Sample::read(path)?;
    let at = |x: f64| ((x.max(0.0) * s.rate as f64) as usize).min(s.len());
    let (a, b) = (at(from.unwrap_or(0.0)), to.map_or(s.len(), at));
    if b <= a { return fail("That part is empty") }
    Ok(((a..b.min(a + s.rate as usize * 20)).map(|i| (s.left[i] + s.right[i]) * 0.5).collect(), s.rate))
}

impl Studio {
    /// Plays the note of a recording on a track's instrument, for nobody to hear, and compares both.
    pub fn beside_recording(&self, id: SongId, track: Id, path: &Path, part: (Option<f64>, Option<f64>), t: &Trial) -> Result<Beside> {
        let (x, rate) = read(path, part.0, part.1)?;
        let first = look(&x, rate, None, t.keys.first().map(|k| *k as f32));
        let Some(first) = first else { return fail("The recording is silent") };
        let Some(key) = t.keys.first().copied().or_else(|| first.sound.note.map(|n| n.round().clamp(0.0, 127.0) as u8)) else { return fail("The recording has no clear note. Say which with `notes`") };
        // It was held until it began to die away for good, or it dies by itself.
        let last = first.course.iter().rposition(|l| *l > -12.0).unwrap_or(0) as f32 * HOP;
        let held = last.clamp(0.4, 4.0);
        let real = look(&x, rate, Some(held), Some(key as f32)).unwrap_or(first);
        let (r, l) = self.try_raw(id, track, &Trial { keys: vec![key], seconds: held as f64, ..t.clone() })?;
        let Some((_, y)) = l.into_iter().next() else { return fail("Nothing was played") };
        let Some(mine) = look(&y, r, Some(held), Some(key as f32)) else { return fail("The instrument is silent on this note") };
        Ok(Beside { key, mine, real, sounds: [(y, r), (x, rate)] })
    }
}

impl Beside {
    pub fn words(&self) -> String {
        let l = differences(&self.mine, &self.real);
        let mut t = format!("{} beside the recording.", kanade_core::theory::note_name(self.key, false));
        if let Some(x) = self.real.sound.note.and_then(|n| crate::timbre::off(self.key as f32, n)) { let _ = write!(t, " The recording is {x}."); }
        if l.is_empty() { t += " No difference stands out." }
        for (a, b) in l { let _ = write!(t, "\n- {a}. Try: {b}"); }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48000;
    /// A tone with `many` overtones, each `step` dB weaker than the one before, with noise and movement.
    fn tone(step: f32, noise: f32, moves: f32, rest: f32) -> Vec<f32> {
        let mut seed = 1u32;
        (0..(RATE as f32 * (2.0 + rest)) as usize).map(|i| {
            let t = i as f32 / RATE as f32;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let hiss = seed as i32 as f32 / i32::MAX as f32;
            let loud = if t < 2.0 { (t / 0.02).min(1.0) } else { 10f32.powf(-1.5 * (t - 2.0) / rest) };
            loud * 0.2 * ((1..=16).map(|h| 10f32.powf(-step * (h - 1) as f32 / 20.0) * (1.0 + moves * (TAU * (2.0 + h as f32 * 0.37) * t).sin()) * (TAU * 220.0 * h as f32 * t).sin()).sum::<f32>() + hiss * noise)
        }).collect()
    }

    #[test]
    fn it_sees_overtones_movement_and_noise() {
        let i = look(&tone(3.0, 0.0, 0.0, 0.1), RATE, Some(2.0), Some(57.0)).unwrap();
        assert!(i.overtones.len() >= 16, "{i:?}");
        for (h, o) in i.overtones.iter().take(12).enumerate() { assert!((o.level + 3.0 * h as f32).abs() < 1.0 && o.moves < 0.3, "{h}: {o:?}") }
        let j = look(&tone(3.0, 0.5, 0.4, 0.1), RATE, Some(2.0), Some(57.0)).unwrap();
        assert!(j.overtones[2].moves > 1.5 && j.overtones[2].noise > i.overtones[2].noise + 10.0, "{:?}\n{:?}", i.overtones[2], j.overtones[2]);
        // The mixture changes with it, but a tone that only swells keeps its mixture.
        assert!(i.uneven < 0.3 && i.turns < 0.3 && j.turns > 1.0, "{} {} {}", i.uneven, i.turns, j.turns);
        let swells: Vec<f32> = tone(3.0, 0.0, 0.0, 0.1).iter().enumerate().map(|(k, v)| v * (1.0 + 0.6 * (TAU * 1.5 * k as f32 / RATE as f32).sin())).collect();
        let k = look(&swells, RATE, Some(2.0), Some(57.0)).unwrap();
        assert!(k.turns < 0.6 && k.overtones[2].moves > 1.5, "{} {:?}", k.turns, k.overtones[2]);
        // Only odd overtones strong, as in a clarinet.
        let reed: Vec<f32> = (0..RATE * 2).map(|k| { let t = k as f32 / RATE as f32; 0.1 * (1..=12).map(|h| if h % 2 == 1 { 1.0 } else { 0.2 } / h as f32 * (TAU * 220.0 * h as f32 * t).sin()).sum::<f32>() }).collect();
        assert!(look(&reed, RATE, Some(1.9), Some(57.0)).unwrap().uneven > 5.0);
    }

    #[test]
    fn it_says_what_is_missing() {
        let look = |x: Vec<f32>| look(&x, RATE, Some(2.0), Some(57.0)).unwrap();
        let (dull, real) = (look(tone(6.0, 0.0, 0.0, 0.04)), look(tone(1.5, 0.4, 0.35, 0.8)));
        let l: Vec<String> = differences(&dull, &real).into_iter().map(|x| x.0).collect();
        for w in ["overtones 2 to 6 are", "stands still", "too clean", "stops"] { assert!(l.iter().any(|x| x.contains(w)), "{w}: {l:#?}") }
        assert!(differences(&real, &real).is_empty());
    }
}
