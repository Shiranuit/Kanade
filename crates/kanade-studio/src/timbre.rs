//! What a single sound is like: how it begins, holds and ends, whether it wavers, and how much of it is tone or air.
//! It stands in for ears, so it says what a listener would notice first.

use std::fmt::Write;

use kanade_core::theory::note_name;
use kanade_core::{Author, Content, Id, Instrument, MASTER, Note, Result, SongId, TempoPoint, fail};
use kanade_engine::Sample;
use kanade_engine::render::Request;
use kanade_export::listen::{REGIONS, spectrum};

use crate::Studio;
use crate::mapping::{self, note_heard};

/// Something that comes back again and again.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Turn {
    /// How far to each side: hundredths of a semitone, or dB.
    pub much: f32,
    /// Times a second.
    pub speed: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Sound {
    /// The key it sounds like, with fractions. None when it has no clear one.
    pub note: Option<f32>,
    /// Its loudest moment, in dB.
    pub level: f32,
    /// Seconds until it is half as loud as it gets, and until it hardly grows any more.
    pub attack: f32,
    pub full: f32,
    /// How far below its loudest it is when the key is let go, in dB, and how long that took.
    pub sunk: f32,
    pub held: f32,
    /// Seconds until it has faded by 40 dB after that.
    pub ring: f32,
    pub waver: Option<Turn>,
    pub throb: Option<Turn>,
    /// Hundredths of a semitone from its beginning to its end.
    pub drift: f32,
    /// Share of the sound that belongs to its note, from 0 (only noise) to 1, and of that, the share of the lowest tone.
    pub tone: f32,
    pub lowest: f32,
    /// How much of the overtones are even ones. Hollow sounds have hardly any.
    pub even: f32,
    /// The middle of the sound, in Hz, and dB below the whole in each region of hearing.
    pub centre: f32,
    pub regions: [f32; 7],
}

const HOP: f32 = 0.01;

/// Regular movement in a row of values a hundredth of a second apart.
fn turning(x: &[f32], least: f32) -> Option<Turn> {
    let n = x.len();
    if n < 60 { return None }
    // Slow changes, such as fading, are no wavering.
    let wide = 25;
    let mut y: Vec<f32> = (0..n).map(|i| { let r = &x[i.saturating_sub(wide)..(i + wide + 1).min(n)]; x[i] - r.iter().sum::<f32>() / r.len() as f32 }).collect();
    // Near the ends that average is lopsided.
    y.drain(..12);
    y.truncate(y.len() - 12);
    let n = y.len();
    let window: Vec<f32> = (0..n).map(|i| 1.0 - (i as f32 / n as f32 * std::f32::consts::TAU).cos()).collect();
    let all: f32 = y.iter().zip(&window).map(|(v, w)| (v * w).powi(2)).sum();
    let strength = |hz: f32| {
        let (mut a, mut b) = (0f32, 0f32);
        for (i, v) in y.iter().enumerate() {
            let (s, c) = (i as f32 * HOP * hz * std::f32::consts::TAU).sin_cos();
            a += v * window[i] * c;
            b += v * window[i] * s;
        }
        (a * a + b * b).sqrt() * 2.0 / n as f32
    };
    let (speed, much) = (25..=140).map(|i| i as f32 * 0.1).map(|hz| (hz, strength(hz))).max_by(|a, b| a.1.total_cmp(&b.1))?;
    // How much of the movement this one turn explains.
    let own = much * much / 2.0 * window.iter().map(|w| w * w).sum::<f32>();
    (much >= least && own > all * 0.45).then_some(Turn { much, speed })
}

/// How long one turn of the wave is around `at`, if it is near `guess` samples.
pub(crate) fn turn_at(x: &[f32], at: usize, guess: f32, rate: f32) -> Option<f32> {
    let size = ((guess * 2.5) as usize).max((rate * 0.025) as usize);
    let (lo, hi) = ((guess * 0.84) as usize, (guess * 1.19) as usize + 2);
    let from = at.checked_sub((size + hi) / 2)?;
    let part = x.get(from..from + size + hi + 1)?;
    let step = (size / 600).max(1);
    let same = |lag: usize| {
        let (mut r, mut e) = (0f32, 1e-12f32);
        for i in (0..size).step_by(step) { let (a, b) = (part[i], part[i + lag]); r += a * b; e += a * a + b * b; }
        2.0 * r / e
    };
    let l: Vec<f32> = (lo..=hi).map(same).collect();
    let i = (1..l.len() - 1).max_by(|a, b| l[*a].total_cmp(&l[*b]))?;
    if l[i] < 0.75 { return None }
    let (a, b, c) = (l[i - 1], l[i], l[i + 1]);
    let bend = if 2.0 * b - a - c > 1e-9 { ((c - a) / (2.0 * (2.0 * b - a - c))).clamp(-0.5, 0.5) } else { 0.0 };
    Some((lo + i) as f32 + bend)
}

/// Studies one note or sound. `held` tells for how many seconds the key was down, and `asked` which key it was.
pub fn study(x: &[f32], rate: u32, held: Option<f32>, asked: Option<f32>) -> Option<Sound> {
    let r = rate as f32;
    let peak = x.iter().fold(0f32, |a, b| a.max(b.abs()));
    if peak < 3e-5 { return None }
    let first = x.iter().position(|v| v.abs() > peak * 0.02)?;
    let x = &x[first..];
    let mut s = Sound::default();
    let period = |key: f32| r / (440.0 * 2f32.powf((key - 69.0) / 12.0));
    let clear = |key: f32| { let g = period(key); (1..8).filter(|i| turn_at(x, (r * (0.05 + 0.04 * *i as f32)) as usize, g, r).is_some()).count() >= 4 };
    s.note = note_heard(x, r).or_else(|| asked.filter(|k| clear(*k)));

    // The level, a hundred times a second.
    let hop = (r * HOP) as usize;
    let wide = s.note.map_or(0.02, |k| (2.0 * period(k) / r).max(0.02));
    let half = (wide * r / 2.0) as usize;
    let level: Vec<f32> = (0..x.len() / hop).map(|i| { let p = &x[(i * hop).saturating_sub(half)..(i * hop + half).min(x.len())]; 10.0 * (p.iter().map(|v| v * v).sum::<f32>() / p.len().max(1) as f32).max(1e-12).log10() }).collect();
    let end = held.map_or(level.len(), |h| (h / HOP) as usize).clamp(1, level.len().max(1));
    let top = level.get(..end)?.iter().copied().fold(-120f32, f32::max);
    let reaches = |below: f32| level.iter().position(|l| *l > top - below).unwrap_or(0) as f32 * HOP;
    (s.level, s.attack, s.full) = (top, reaches(6.0), reaches(1.5));
    // Short sounds end by themselves.
    let last = level[..end].iter().rposition(|l| *l > top - 60.0).unwrap_or(0) + 1;
    (s.sunk, s.held) = (top - level[end - 1], end.min(last) as f32 * HOP);
    let from = level[end - 1].max(top - 60.0);
    s.ring = level[end - 1..].iter().position(|l| *l < from - 40.0).unwrap_or(level.len() - end) as f32 * HOP;

    // The pitch over time, from after the beginning to the end.
    let (a, b) = ((s.attack / HOP) as usize + 6, end.min(last).saturating_sub(4));
    if let Some(key) = s.note {
        let guess = period(key);
        let track: Vec<Option<f32>> = (a..b).map(|i| turn_at(x, i * hop, guess, r).map(|p| 1200.0 * (guess / p).log2())).collect();
        let known: Vec<f32> = track.iter().flatten().copied().collect();
        if known.len() > 20 {
            let mean = |l: &[f32]| l.iter().sum::<f32>() / l.len().max(1) as f32;
            let fifth = known.len() / 5;
            s.drift = mean(&known[known.len() - fifth..]) - mean(&known[..fifth]);
            if s.drift.abs() < 60.0 { let mut l = known.clone(); l.sort_by(f32::total_cmp); s.note = Some(key + l[l.len() / 2] / 100.0); }
            // Lost moments keep the pitch before them.
            let mut now = known[0];
            let whole: Vec<f32> = track.iter().map(|p| { now = p.unwrap_or(now); now }).collect();
            if known.len() * 4 > track.len() * 3 { s.waver = turning(&whole, 4.0) }
        }
    }
    if a < b { s.throb = turning(&level[a..b], 0.5) }

    // What it is made of, in its steady part.
    let (from, to) = ((a.min(b.saturating_sub(12)) * hop).min(x.len() - 1), (b.max(12) * hop).min(x.len()));
    let (power, bin) = spectrum(&x[from..to.max(from + 1)], rate);
    let sum = |lo: f32, hi: f32| power.iter().enumerate().skip((lo / bin).max(1.0) as usize).take_while(|(k, _)| (*k as f32) * bin < hi).map(|p| p.1).sum::<f32>();
    let all = sum(30.0, 18000.0).max(1e-20);
    for (i, (_, lo, hi)) in REGIONS.iter().enumerate() { s.regions[i] = 10.0 * (sum(*lo, *hi) / all).max(1e-8).log10() }
    s.centre = power.iter().enumerate().skip((30.0 / bin) as usize).take_while(|(k, _)| *k as f32 * bin < 18000.0).map(|(k, p)| k as f32 * bin * p).sum::<f32>() / all;
    if let Some(key) = s.note {
        let f = r / period(key);
        let sway = 2f32.powf((s.waver.map_or(0.0, |w| w.much) + s.drift.abs() / 2.0) / 1200.0) - 1.0;
        let (mut own, mut lowest, mut even) = (0f32, 0f32, 0f32);
        for h in 1..200 {
            let middle = f * h as f32;
            let reach = 4.0 * bin + middle * (sway + 0.002);
            if middle > 16000.0 || reach > f * 0.3 { break }
            let line = sum(middle - reach, middle + reach);
            // Noise lies below the lines as well as between them.
            let floor = (sum(middle - f * 0.5, middle - reach) + sum(middle + reach, middle + f * 0.5)) * 2.0 * reach / (f - 2.0 * reach);
            let line = (line - floor).max(0.0);
            own += line;
            if h == 1 { lowest = line } else if h % 2 == 0 { even += line }
        }
        s.tone = (own / all).min(1.0);
        s.lowest = lowest / own.max(1e-20);
        s.even = even / (own - lowest).max(1e-20);
    }
    Some(s)
}

fn time(x: f32) -> String {
    if x < 0.095 { format!("{:.0} ms", x * 1000.0) } else { format!("{x:.1} s") }
}

/// One remark: what is said, and the numbers behind it.
pub type Remark = (String, String);

impl Sound {
    /// What a listener would say, the most striking first.
    pub fn traits(&self) -> Vec<Remark> {
        let mut t: Vec<Remark> = vec![];
        let mut say = |x: &str, about: String| t.push((x.into(), about));
        let noise = 10.0 * (1.0 - self.tone).max(1e-5).log10();
        let pure = self.note.is_some() && self.tone > 0.9 && self.lowest > 0.97;
        let waver = self.waver.filter(|w| w.much >= 8.0);
        let sways = |w: Turn| format!("{:.0} hundredths of a semitone, {:.1} a second", w.much, w.speed);
        let saw = waver.filter(|w| pure && w.much >= 15.0 && (3.5..9.0).contains(&w.speed));
        if let Some(w) = saw { say("a pure tone that wavers: close to a musical saw", sways(w)) }
        else if pure { say("nearly a pure tone, without overtones: like a whistle or a test tone, artificial when it stands alone", String::new()) }
        else if self.note.is_none() || self.tone < 0.12 { say(if self.regions[..3].iter().any(|r| *r > -4.0) { "no clear note: a low drum, a rumble or a chord" } else { "no clear note: noise, air, a drum or a chord" }, String::new()) }
        else { say(match noise { n if n > -2.2 => "more air or noise than tone", n if n > -10.0 => "a tone with much air or noise in it", n if n > -20.0 => "a tone with some breath or noise in it", _ => "a clean tone" }, String::new()) }
        if !pure && self.note.is_some() && self.tone > 0.6 {
            if self.lowest < 0.03 { say("its lowest tone is very weak", String::new()) }
            else if self.lowest > 0.9 { say("few overtones: soft and round", String::new()) }
            if self.even < 0.08 && self.lowest < 0.88 { say("hollow, as a clarinet: it lacks every other overtone", String::new()) }
        }
        if let Some(w) = waver.filter(|_| saw.is_none()) { say(match w.much { x if x < 15.0 => "a light vibrato", x if x < 35.0 => "a clear vibrato", x if x < 70.0 => "a strong vibrato", _ => "a very strong wobble in pitch" }, sways(w)) }
        if let Some(w) = self.throb.filter(|w| w.much >= 1.5) { say(if w.much < 3.0 { "pulses in loudness" } else { "throbs strongly in loudness" }, format!("{:.1} dB, {:.1} a second", w.much, w.speed)) }
        if self.drift.abs() > 25.0 { say(if self.drift > 0.0 { "its pitch rises while it lasts" } else { "its pitch falls while it lasts" }, format!("{:.0} hundredths of a semitone", self.drift.abs())) }
        say(match self.attack { x if x < 0.03 => "begins at once", x if x < 0.08 => "begins softly", x if x < 0.25 => "swells in", _ => "swells in slowly: late for quick notes" }, time(self.attack));
        if self.full > 0.5 { say("goes on growing", format!("until {}", time(self.full))) }
        if self.held < 0.35 { say("short", time(self.held)) }
        else if self.sunk > 25.0 { say("fades away by itself, as something struck or plucked", String::new()) }
        else if self.sunk > 6.0 { say("sinks while held", format!("{:.0} dB", self.sunk)) }
        else { say("holds", String::new()) }
        if self.ring > 1.0 { say("rings on long after", time(self.ring)) }
        let place = self.note.map_or(1.0, |n| self.centre / (440.0 * 2f32.powf((n - 69.0) / 12.0)));
        say(match self.centre { c if c < 250.0 => "deep", c if c < 900.0 && place < 2.2 => "dark and soft", c if c < 1500.0 => "warm", c if c < 3200.0 => "bright", _ => "sharp, hissing at the top" }, format!("centre {:.0} Hz", self.centre));
        t
    }
}

/// A remark in one piece.
pub fn said((x, about): &Remark) -> String {
    if about.is_empty() { x.clone() } else { format!("{x} ({about})") }
}

/// How far a sound is from the key that was asked for, in words, when it matters.
pub fn off(asked: f32, heard: f32) -> Option<String> {
    let by = heard - asked;
    let octaves = (by / 12.0).round();
    let rest = by - octaves * 12.0;
    let way = |x: f32| if x > 0.0 { "high" } else { "low" };
    if octaves != 0.0 && rest.abs() < 1.0 {
        let much = if octaves.abs() == 1.0 { "an octave".into() } else { format!("{} octaves", octaves.abs()) };
        return Some(format!("{much} too {}", way(octaves)) + &if rest.abs() > 0.12 { format!(", and {:.0} hundredths of a semitone too {}", rest.abs() * 100.0, way(rest)) } else { String::new() });
    }
    if by.abs() >= 1.0 { return Some(format!("{:.1} semitones too {}", by.abs(), way(by))) }
    (by.abs() > 0.12).then(|| format!("{:.0} hundredths of a semitone too {}", by.abs() * 100.0, way(by)))
}

/// Several notes of one instrument, as text: what they share first, then what differs.
pub fn words(notes: &[(f32, Option<Sound>)]) -> String {
    let mut t = String::new();
    let name = |k: f32| note_name(k.round().clamp(0.0, 127.0) as u8, false);
    let known: Vec<(String, f32, &Sound, Vec<Remark>)> = notes.iter().filter_map(|(k, s)| s.as_ref().map(|s| (name(*k), *k, s, s.traits()))).collect();
    let silent: Vec<String> = notes.iter().filter(|n| n.1.is_none()).map(|n| name(n.0)).collect();
    if !silent.is_empty() { let _ = writeln!(t, "SILENT: {}", silent.join(", ")); }
    let (good, bad): (Vec<_>, Vec<_>) = known.iter().filter_map(|(n, k, s, _)| Some((n.clone(), off(*k, s.note?)))).partition(|x| x.1.is_none());
    for (n, x) in &bad { let _ = writeln!(t, "OUT OF TUNE: {n} is {}", x.as_deref().unwrap_or("")); }
    if !good.is_empty() { let _ = writeln!(t, "In tune: {}", good.iter().map(|x| x.0.as_str()).collect::<Vec<_>>().join(", ")); }
    if let (Some(lo), Some(hi)) = (known.iter().min_by(|a, b| a.2.level.total_cmp(&b.2.level)), known.iter().max_by(|a, b| a.2.level.total_cmp(&b.2.level))) && hi.2.level - lo.2.level > 6.0 {
        let _ = writeln!(t, "UNEVEN: {} is {:.0} dB softer than {}, struck equally hard", lo.0, hi.2.level - lo.2.level, hi.0);
    }
    // Remarks in the order they come up, each with the notes it is true for.
    let mut all: Vec<(&str, Vec<(&str, &str)>)> = vec![];
    for (n, _, _, l) in &known {
        for (x, about) in l {
            match all.iter_mut().find(|a| a.0 == x) { Some(a) => a.1.push((n, about)), None => all.push((x, vec![(n, about)])) }
        }
    }
    all.sort_by_key(|a| a.1.len() < known.len());
    for (x, l) in all {
        let every = l.len() == known.len();
        let _ = writeln!(t, "- {}{x}{}", if every { String::new() } else { format!("{}: ", l.iter().map(|n| n.0).collect::<Vec<_>>().join(", ")) }, if l[0].1.is_empty() { String::new() } else { format!(" ({})", l.iter().map(|n| n.1).collect::<Vec<_>>().join("; ")) });
    }
    t.trim_end().into()
}

/// How to try an instrument.
#[derive(Debug, Clone)]
pub struct Trial {
    /// Keys to press. Those its notes use most, when empty.
    pub keys: Vec<u8>,
    pub seconds: f64,
    pub velocity: u8,
    /// With the effects of its track.
    pub effects: bool,
}

impl Default for Trial {
    fn default() -> Self {
        Self { keys: vec![], seconds: 2.0, velocity: 90, effects: false }
    }
}

impl Studio {
    /// Plays single notes of one track's instrument, for nobody to hear, and studies each.
    pub fn try_sound(&self, id: SongId, track: Id, t: &Trial) -> Result<Vec<(f32, Option<Sound>)>> {
        let drums = self.song(id)?.project().track(track)?.instrument().is_some_and(|i| i.is_drums());
        let (rate, l) = self.try_raw(id, track, t)?;
        let long = t.seconds.clamp(0.1, 10.0) as f32;
        Ok(self.cores.share(&l, |(k, x)| (*k, study(x, rate, Some(long), (!drums).then_some(*k)))))
    }

    /// The same, as it sounds: each key with its sound in one channel, and the rate.
    pub fn try_raw(&self, id: SongId, track: Id, t: &Trial) -> Result<(u32, Vec<(f32, Vec<f32>)>)> {
        let p = self.song(id)?.project();
        let Some(i) = p.track(track)?.instrument().cloned() else { return fail("Only instruments can be tried note by note") };
        let mut keys = t.keys.clone();
        if keys.is_empty() {
            let mut used: Vec<u8> = p.clips.iter().filter(|c| c.track == track).filter_map(|c| p.pattern(c.pattern()?).ok()).flat_map(|q| q.notes.iter().map(|n| n.pitch)).collect();
            used.sort();
            used.dedup();
            let most = if i.is_drums() { 8 } else { 4 };
            keys = match used.len() {
                0 => match &*i { Instrument::Sampler { zones, .. } if !zones.is_empty() => [0, zones.len() / 2, zones.len() - 1].map(|k| zones[k].root.round() as u8).to_vec(), _ => vec![48, 60, 72] },
                n if n <= most => used,
                n => (0..most).map(|k| used[k * (n - 1) / (most - 1)]).collect(),
            };
            keys.dedup();
        }
        if keys.len() > 24 { return fail("At most 24 notes at once") }
        let long = t.seconds.clamp(0.1, 10.0);
        let each = long + 2.0;
        let whole = each * keys.len() as f64;
        let r = self.render(id, &Request { end: Some(whole), tail: 0.0, ..Default::default() }, |p| {
            p.tracks.retain(|x| x.id == track || x.id == MASTER || (t.effects && x.is_bus()));
            for x in &mut p.tracks {
                (x.mute, x.solo, x.frozen, x.layer) = (false, false, false, None);
                if x.id == MASTER { (x.gain_db, x.pan) = (0.0, 0.0); x.effects.clear() }
                if x.id == track && !t.effects { (x.gain_db, x.pan, x.output) = (0.0, 0.0, Some(MASTER)); x.effects.clear(); x.sends.clear() }
            }
            p.tempo = vec![TempoPoint { beat: 0.0, bpm: 60.0 }];
            for l in [&mut p.markers] { l.clear() }
            (p.clips, p.patterns, p.automation, p.layers, p.choices, p.loop_range) = (vec![], vec![], vec![], vec![], vec![], None);
            let q = p.add_pattern("Trial", whole);
            if let Ok(q) = p.pattern_mut(q) { q.notes = keys.iter().enumerate().map(|(i, k)| Note::new(i as f64 * each, long, *k, t.velocity.clamp(1, 127))).collect() }
            let _ = p.add_clip(track, 0.0, whole, Content::Pattern { pattern: q });
        })?;
        if let Some(x) = r.problems.first() { return fail(x.clone()) }
        let x: Vec<f32> = r.sound[0].iter().zip(&r.sound[1]).map(|(a, b)| (a + b) * 0.5).collect();
        let at = |i: usize| ((i as f64 * each * r.rate as f64) as usize).min(x.len());
        Ok((r.rate, keys.iter().enumerate().map(|(i, k)| (*k as f32, x[at(i)..at(i + 1)].to_vec())).collect()))
    }

    /// Listens to every recording of an instrument, then corrects what is wished. Tells what was done.
    pub fn mend(&self, id: SongId, track: Id, m: Mend, by: &Author) -> Result<Vec<String>> {
        let p = self.song(id)?.project();
        let Some(Instrument::Sampler { zones, envelope }) = p.track(track)?.instrument().map(|i| &**i) else { return fail("Only instruments made of recordings can be corrected. For others, move or strengthen the notes with pattern_shape") };
        if zones.iter().all(|z| z.one_shot) { return fail("Drums are left as they were recorded") }
        let heard = self.cores.share(zones, |z| Sample::read(&z.path).ok().map(|s| (note_heard(&s.left, s.rate as f32), mapping::loudest(&s), mapping::late(&s))));
        let (mut new, mut said, mut envelope) = (zones.clone(), vec![], *envelope);
        if m.tune { (new, said) = mapping::tune(&new, &heard.iter().map(|h| h.and_then(|h| h.0)).collect::<Vec<_>>()) }
        if m.even { said.extend(mapping::even(&mut new, &heard.iter().map(|h| h.map(|h| h.1)).collect::<Vec<_>>())) }
        if m.prompt {
            let l = mapping::prompt(&mut new, &heard.iter().map(|h| h.map(|h| h.2)).collect::<Vec<_>>());
            // Cut into, a sound needs a short fade.
            if !l.is_empty() { envelope.attack = envelope.attack.max(0.03) }
            said.extend(l);
        }
        if new == *zones { said.insert(0, "Nothing to correct".into()); return Ok(said) }
        self.edit(id, by, "Correct recordings", |p| {
            if let Instrument::Sampler { zones, envelope: e } = p.sound_mut(track)? { (*zones, *e) = (new, envelope) }
            Ok(())
        })?;
        Ok(said)
    }
}

/// What to correct about the recordings of an instrument.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mend {
    pub tune: bool,
    /// Equally loud when struck equally hard.
    pub even: bool,
    /// Without slow beginnings.
    pub prompt: bool,
}

/// Studies a sound file, or a part of one in seconds.
pub fn of_file(path: &std::path::Path, from: Option<f64>, to: Option<f64>) -> Result<Option<Sound>> {
    let s = Sample::read(path)?;
    let at = |x: f64| ((x.max(0.0) * s.rate as f64) as usize).min(s.len());
    let (a, b) = (at(from.unwrap_or(0.0)), to.map_or(s.len(), at));
    if b <= a { return fail("That part is empty") }
    let x: Vec<f32> = (a..b.min(a + s.rate as usize * 20)).map(|i| (s.left[i] + s.right[i]) * 0.5).collect();
    Ok(study(&x, s.rate, None, None))
}
