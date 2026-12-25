//! Looks a song over: what is broken, and what may not be meant. Finds faults only; whether it is good is for ears.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use kanade_core::theory::{self, note_name};
use kanade_core::{Content, Echo, Id, MASTER, Project, Result, SongId, Source, Spot, fail, midi};
use kanade_engine::{Request, Sample, render::Stereo};
use kanade_export::{self as sound, listen};

use crate::text::num;
use crate::{Studio, lock};

#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    /// It cannot stay this way. Otherwise it is worth a look, and may be meant.
    pub must: bool,
    pub text: String,
    /// Where in the song.
    pub spot: Option<Spot>,
}

#[derive(Debug, Clone, Default)]
pub struct Wish {
    /// Beats. The whole song when empty.
    pub range: Option<(f64, f64)>,
    /// Look at the seam as well. Without a choice, when the song has a looped part or a recipe for one.
    pub looped: Option<bool>,
}

const RATE: u32 = 48000;
/// Seconds between the moments that are compared.
const EVERY: f64 = 0.25;

fn sum(list: &[&Stereo]) -> Stereo {
    let n = list.iter().map(|x| x[0].len()).max().unwrap_or(0);
    [0, 1].map(|s| (0..n).map(|i| list.iter().map(|x| x[s].get(i).copied().unwrap_or(0.0)).sum()).collect())
}

/// Plays the song silently and says what stands out, the worst first.
pub fn check(s: &Studio, song: SongId, w: &Wish, progress: impl FnMut(f32) -> bool + Send) -> Result<Vec<Finding>> {
    let p = s.current(song)?;
    let range = w.range.or(p.loop_range.filter(|_| w.looped == Some(true)));
    let (from, to) = range.unwrap_or((0.0, p.end()));
    let mut out = vec![];
    let mut say = |must: bool, text: String, tracks: Vec<Id>, a: f64, b: f64| out.push(Finding { must, text, spot: Some(Spot { tracks, pattern: None, from: a, to: b.max(a + 0.25), keys: None }) });
    let bar = p.beats_per_bar as f64;
    let bar_of = |b: f64| (b / bar + 1e-6).floor() as i64 + 1;
    let clock = p.clock();
    let second = |b: f64| clock.seconds(b) - clock.seconds(from);
    let name = |id: Id| p.track(id).map_or("?", |t| t.name.as_str());
    let any_solo = p.tracks.iter().any(|t| p.is_solo(t));
    let heard = |id: Id| p.track(id).is_ok_and(|t| !p.is_muted(t) && (!any_solo || p.is_solo(t)));

    // --- the sound: the whole with every track, and every layer by itself
    let layers = if p.layers.is_empty() { vec![] } else { crate::export::layers(&p) };
    let steps = layers.len() + 1;
    let state = Mutex::new((progress, vec![0f32; steps]));
    let tell = |i: usize, x: f32| {
        let (f, parts) = &mut *lock(&state);
        parts[i] = x;
        let all = parts.iter().sum::<f32>() / steps as f32 * 0.9;
        f(all) && crate::jobs::tell(all)
    };
    let q = s.prepared(&p, RATE, range, false, |x| tell(0, x * 0.5))?;
    let rows: Vec<Id> = p.rows().map(|t| t.id).collect();
    let jobs: Vec<usize> = (0..steps).collect();
    let mut made = s.cores.share(&jobs, |&i| match i {
        0 => s.play_out(&q, &Request { rate: RATE, range, end: Some(p.end()), stems: rows.clone(), ..Default::default() }, |x| tell(0, 0.5 + x * 0.5)),
        i => s.play_out(&q.only(&layers[i - 1].1, false), &Request { rate: RATE, range, end: Some(to), ..Default::default() }, |x| tell(i, x)),
    }).into_iter().collect::<Result<Vec<_>>>()?;
    let mut whole = made.remove(0);
    for x in &whole.problems { say(true, x.clone(), vec![], from, to) }

    let l = sound::loudness(&whole.sound, RATE)?;
    if let Some(x) = s.style_of(song, &p) { for (text, tracks) in x.compare(&p, Some((&whole.sound, RATE)))? { say(false, text, tracks, from, to) } }
    let limited = p.track(MASTER).is_ok_and(|t| t.effects.iter().any(|e| e.enabled && matches!(*e.kind, kanade_core::EffectKind::Limiter { .. })));
    if l.true_peak > 0.0 {
        // The loudest place shows where to begin.
        let at = (0..whole.sound[0].len()).max_by(|a, b| { let v = |i: usize| whole.sound[0][i].abs().max(whole.sound[1][i].abs()); v(*a).total_cmp(&v(*b)) }).unwrap_or(0);
        let beat = clock.beat(clock.seconds(from) + at as f64 / RATE as f64);
        say(true, format!("The song is too loud by {:.1} dB and will distort, most in bar {}. Lower the tracks{}", l.true_peak, bar_of(beat), if limited { "" } else { ", or put a limiter on Master" }), vec![MASTER], beat, beat + 1.0);
    } else if l.true_peak > -0.5 && l.integrated > -70.0 {
        say(false, format!("Peaks reach {:.1} dB. Leave 1 dB, because MP3 and similar files add a little", l.true_peak), vec![MASTER], from, to);
    }
    if l.integrated <= -70.0 {
        say(true, "The song is silent".into(), vec![], from, to);
        return Ok(out);
    }
    if l.integrated < -30.0 { say(false, format!("The song is very quiet ({:.0} LUFS)", l.integrated), vec![MASTER], from, to) }
    let same = listen::sameness(&whole.sound);
    if same < -0.1 { say(false, "Left and right cancel each other: on a phone or a single speaker much of the song disappears".into(), vec![], from, to) }

    // --- every track
    let cells: Vec<Vec<[f32; listen::BANDS]>> = s.cores.share(&whole.stems, |x| listen::bands(&x.1, RATE, EVERY));
    let level = |c: &[f32; listen::BANDS]| c.iter().sum::<f32>();
    let placed = |id: Id| p.clips.iter().filter(move |c| c.track == id && !c.mute && c.end() > from && c.start < to);
    let mut tireless = vec![];
    for ((id, x), c) in whole.stems.iter().zip(&cells) {
        let empty = placed(*id).all(|c| c.pattern().is_some_and(|q| p.pattern(q).is_ok_and(|q| q.notes.is_empty())));
        if empty || !heard(*id) { continue }
        if x.iter().flatten().all(|v| v.abs() < 1e-4) {
            let start = placed(*id).map(|c| c.start).fold(f64::INFINITY, f64::min);
            say(true, format!("{} has something to play but makes no sound", name(*id)), vec![*id], start.max(from), to);
            continue;
        }
        let loud = c.iter().map(level).fold(0f32, f32::max);
        let bars = ((to - from) / bar).ceil() as usize;
        let mut on = vec![false; bars];
        for (i, v) in c.iter().enumerate() {
            let b = ((clock.beat(clock.seconds(from) + (i as f64 + 0.5) * EVERY) - from) / bar) as usize;
            if level(v) > loud * 1e-4 && let Some(x) = on.get_mut(b) { *x = true }
        }
        // A bar counts as a rest when half of it is still; long tails would hide shorter ones.
        if bars >= 16 && on.iter().all(|x| *x) { tireless.push(*id) }
    }
    if !tireless.is_empty() {
        let who: Vec<&str> = tireless.iter().map(|t| name(*t)).collect();
        say(false, format!("{} never rest{} in {} bars. A pause gives the others room", who.join(", "), if who.len() == 1 { "s" } else { "" }, ((to - from) / bar).ceil()), tireless.clone(), from, to);
    }

    // --- who hides whom
    let weigh = |x: f32| x.max(0.0).powf(0.3);
    for (b, (id, _)) in whole.stems.iter().enumerate() {
        let own = &cells[b];
        let loud = own.iter().map(level).fold(0f32, f32::max);
        if loud < 1e-7 { continue }
        let mut worst: Option<(usize, f32)> = None;
        for a in (0..cells.len()).filter(|a| *a != b) {
            let (mut hidden, mut all) = (0f32, 0f32);
            for (x, y) in own.iter().zip(&cells[a]).filter(|(x, _)| level(x) > loud * 1e-3) {
                for (x, y) in x.iter().zip(y) {
                    all += weigh(*x);
                    if *y > *x * 6.0 { hidden += weigh(*x) }
                }
            }
            let part = if all > 0.0 { hidden / all } else { 0.0 };
            if part > worst.map_or(0.8, |w| w.1) { worst = Some((a, part)) }
        }
        if let Some((a, part)) = worst {
            let other = whole.stems[a].0;
            say(false, format!("{} is hard to hear: {} covers {:.0}% of it. Give them different registers, or change their levels", name(*id), name(other), part * 100.0), vec![*id, other], from, to);
        }
    }

    // --- notes
    let pitched = |id: Id| p.track(id).is_ok_and(|t| t.instrument().is_some_and(|i| !i.is_drums()));
    let notes: Vec<_> = midi::song_notes(&p).into_iter().filter(|n| pitched(n.0) && heard(n.0) && n.1.end() > from && n.1.start < to).collect();
    let flats = p.key.is_some_and(|k| k.flats());
    let mut rubs: Vec<((Id, Id), f64, Vec<(f64, String)>)> = vec![];
    for (i, (a, x)) in notes.iter().enumerate() {
        for (b, y) in notes[i + 1..].iter().filter(|n| n.0 != *a) {
            let together = x.end().min(y.end()) - x.start.max(y.start);
            let (low, high) = (x.pitch.min(y.pitch), x.pitch.max(y.pitch));
            // A half step, or an octave and a half step, held for long or struck together on a beat. Shorter ones pass by.
            let struck = (x.start - y.start).abs() < 0.05 && (x.start - x.start.round()).abs() < 0.05;
            if together < if struck { 0.5 } else { 1.0 } - 0.02 || !matches!(high - low, 1 | 13) { continue }
            let pair = (*a.min(b), *a.max(b));
            let at = x.start.max(y.start);
            let what = format!("bar {} beat {} ({} against {})", bar_of(at), num(at.rem_euclid(bar) + 1.0), note_name(low, flats), note_name(high, flats));
            match rubs.iter_mut().find(|r| r.0 == pair) { Some(r) => { r.1 += together; r.2.push((at, what)) } None => rubs.push((pair, together, vec![(at, what)])) }
        }
    }
    rubs.sort_by(|a, b| b.1.total_cmp(&a.1));
    let others = rubs.len().saturating_sub(5);
    for ((a, b), _, mut list) in rubs.into_iter().take(5) {
        list.sort_by(|x, y| x.0.total_cmp(&y.0));
        list.dedup_by(|x, y| x.1 == y.1);
        let more = list.len().saturating_sub(4);
        let (first, last) = (list[0].0, list[list.len() - 1].0);
        let layer = |id: Id| p.track(id).ok().and_then(|t| t.layer).and_then(|l| p.layer(l).ok()).map_or(String::new(), |l| format!(" (layer {})", l.name));
        let what: Vec<String> = list.into_iter().take(4).map(|x| x.1).collect();
        say(false, format!("{}{} and {}{} rub against each other: {}{}", name(a), layer(a), name(b), layer(b), what.join(", "), if more > 0 { format!(" and {more} more") } else { String::new() }), vec![a, b], first, last + 1.0);
    }
    if others > 0 { say(false, format!("{others} more pairs of tracks rub in places, but for a shorter time"), vec![], from, to) }
    let only: Vec<_> = notes.iter().map(|n| n.1).collect();
    if !only.is_empty() {
        let best = theory::guess_keys(&only);
        match p.key {
            None => say(false, format!("No key is chosen. The notes fit {}", best.iter().take(2).map(|k| k.0.name()).collect::<Vec<_>>().join(" or ")), vec![], from, to),
            Some(k) => {
                let whole: f64 = only.iter().map(|n| n.length).sum();
                let inside = only.iter().filter(|n| k.contains(n.pitch)).map(|n| n.length).sum::<f64>() / whole.max(1e-9);
                if inside < 0.8 {
                    let other = best.first().filter(|b| b.1 > inside + 0.08).map_or(String::new(), |b| format!(". They fit {} better", b.0.name()));
                    say(false, format!("{:.0}% of the notes lie outside {}{other}", (1.0 - inside) * 100.0, k.name()), vec![], from, to);
                }
            }
        }
    }

    // --- recordings with a pulse of their own
    for (id, x) in whole.stems.iter().filter(|x| p.track(x.0).is_ok_and(|t| t.source == Source::Recordings)) {
        let long = placed(*id).filter(|c| matches!(c.content, Content::Audio { .. })).map(|c| second(c.end().min(to)) - second(c.start.max(from))).fold(0.0, f64::max);
        if long < 6.0 || p.tempo.len() > 1 { continue }
        let found = listen::tempos(x, RATE);
        let bpm = p.bpm() as f32;
        let family = |t: f32| [0.25, 1.0 / 3.0, 0.5, 2.0 / 3.0, 0.75, 1.0, 4.0 / 3.0, 1.5, 2.0, 3.0, 4.0].iter().any(|f| (t / (bpm * f) - 1.0).abs() < 0.025);
        if let Some(best) = found.first().filter(|b| b.1 > 0.25 && !family(b.0)) && found.iter().filter(|f| family(f.0)).all(|f| f.1 < best.1 * 0.8) {
            say(false, format!("{} seems to go at {:.0} beats per minute, the song at {}", name(*id), best.0, num(p.bpm())), vec![*id], from, to);
        }
    }

    // --- layers: alone and in pairs
    let mut alone: Vec<Stereo> = made.iter_mut().map(|m| std::mem::take(&mut m.sound)).collect();
    if alone.len() > 1 {
        let ids = |i: usize| layers[i].1.clone();
        let bands: Vec<_> = s.cores.share(&alone, |x| listen::bands(x, RATE, EVERY));
        let low: Vec<f32> = bands.iter().map(|b| b.iter().map(|c| c[..7].iter().sum::<f32>()).sum()).collect();
        let every: f32 = bands.iter().flatten().map(level).sum();
        let deep: f32 = low.iter().sum();
        if deep > every * 0.02 && let Some(i) = low.iter().position(|x| *x > deep * 0.95) && !layers[i].2 {
            say(false, format!("Only the layer {} has deep sounds. Without it the others are thin: mark it as needed, or give another one some bass", layers[i].0), ids(i), from, to);
        }
        for (i, b) in bands.iter().enumerate() {
            let loud = b.iter().map(level).fold(0f32, f32::max);
            let quiet = b.iter().filter(|c| level(c) < 1e-7).count() as f32 / b.len().max(1) as f32;
            if loud < 1e-7 { say(true, format!("The layer {} is silent", layers[i].0), ids(i), from, to) }
            else if quiet > 0.8 { say(false, format!("The layer {} is silent {:.0}% of the time", layers[i].0, quiet * 100.0), ids(i), from, to) }
        }
        let pairs: Vec<(usize, usize)> = (0..alone.len()).flat_map(|a| (a..alone.len()).map(move |b| (a, b))).collect();
        let peaks = s.cores.share(&pairs, |&(a, b)| { let x = if a == b { sum(&[&alone[a]]) } else { sum(&[&alone[a], &alone[b]]) }; sound::loudness(&x, RATE).map_or(-100.0, |l| l.true_peak) });
        for (&(a, b), peak) in pairs.iter().zip(&peaks) {
            // Layers are written without the effects of the master, so its limiter does not help them.
            if *peak > 0.0 {
                let who = if a == b { format!("The layer {} alone is", layers[a].0) } else { format!("The layers {} and {} together are", layers[a].0, layers[b].0) };
                let mut t = ids(a);
                if a != b { t.extend(ids(b)) }
                // One that is too loud alone is not told again with every other.
                if a == b || peaks[pairs.iter().position(|q| *q == (a, a)).unwrap_or(0)] <= 0.0 && peaks[pairs.iter().position(|q| *q == (b, b)).unwrap_or(0)] <= 0.0 {
                    say(a == b && p.recipes.iter().any(|r| r.layers && !r.master), format!("{who} too loud by {peak:.1} dB when exported as layers, before the effects of Master"), t, from, to);
                }
            }
        }
    }
    alone.clear();

    for x in &p.scenes {
        for l in p.layers.iter().filter(|l| l.needed && x.levels.iter().any(|v| v.layer == l.id && !v.on)) {
            say(false, format!("The scene {} leaves out {}, which the others rely on", x.name, l.name), vec![], from, to);
        }
    }

    for o in &p.orders {
        for n in o.sections.iter().filter(|n| p.section(n).is_err()) { say(true, format!("The order {} names the section {n}, which is gone", o.name), vec![], from, to) }
    }

    // --- where the sounds come from
    let all = s.origins(&p);
    let lost: Vec<&crate::origins::Sourced> = all.iter().filter(|x| x.origin.is_none() && x.what != crate::origins::What::Plugin).collect();
    if !lost.is_empty() {
        let names: Vec<String> = lost.iter().flat_map(|x| x.names.clone()).collect();
        say(false, format!("Nobody noted where these sounds come from, and what may be done with them: {}", crate::origins::names(&names, 5)), lost.iter().flat_map(|x| x.tracks.clone()).collect(), from, to);
    }
    for x in &all {
        let Some(o) = &x.origin else { continue };
        let t = o.terms();
        if t.no_sale || t.no_changes || t.alike { say(false, format!("{} is under {}: {}", crate::origins::title(x, o), o.licence, t.words()), x.tracks.clone(), from, to) }
    }

    // --- the seam of a loop
    let looped = w.looped.unwrap_or(p.loop_range.is_some() || p.recipes.iter().any(|r| r.echo != Echo::Keep));
    if looped {
        let (a, b) = range.or(p.loop_range).unwrap_or((from, to));
        let at = |x: f64| (second(x) * RATE as f64).round() as usize;
        // A looped part inside the whole song is cut out of what was played.
        let (first, last) = (at(a), at(b).min(whole.sound[0].len()));
        let mut part: Stereo = [0, 1].map(|s| whole.sound[s][first..last].to_vec());
        if last < whole.sound[0].len() && (b - to).abs() < 1e-6 {
            let rest: Stereo = [0, 1].map(|s| whole.sound[s][last..].to_vec());
            for s in 0..2 { for (i, x) in rest[s].iter().enumerate() { let n = part[s].len(); part[s][i % n] += x } }
        }
        let places: Vec<usize> = (1..).map(|i| a + i as f64 * bar).take_while(|x| *x < b - 1e-6).map(|x| at(x) - first).collect();
        seams(&listen::seam(&part, RATE, &places), "The loop", |must, text| say(must, text, vec![], (b - bar).max(a), b));
        let cut = notes.iter().filter(|(_, n)| n.start < b - 1e-6 && n.end() > b + 0.05).count();
        if cut > 0 { say(false, format!("{cut} notes are still held where the loop ends, and are cut there"), vec![], b - 1.0, b) }
        if ((b - a) / bar).fract().min(1.0 - ((b - a) / bar).fract()) > 0.01 { say(false, format!("The loop is {} bars long, not a whole number", num((b - a) / bar)), vec![], a, b) }
    }
    whole.stems.clear();
    out.sort_by_key(|f| !f.must);
    Ok(out)
}

fn seams(x: &listen::Seam, what: &str, mut say: impl FnMut(bool, String)) {
    if x.click > 1.5 { say(true, format!("{what} clicks where it starts again: the wave jumps {:.1} times as far as beside it", x.click)) }
    let level = x.level > 10.0 && x.level > x.usual_level + 4.0;
    let tone = x.tone > 0.25 && x.tone > x.usual_tone * 1.4;
    if level || tone {
        say(false, format!("{what} can be heard starting again: {}", [level.then(|| format!("the level jumps by {:.0} dB", x.level)), tone.then(|| "the tone changes at once".to_owned())].into_iter().flatten().collect::<Vec<_>>().join(", and ")));
    }
}

/// Looks at sound files instead: do they fit together, and do they loop?
pub fn files(s: &Studio, paths: &[PathBuf], looped: bool) -> Result<Vec<Finding>> {
    if paths.is_empty() { return fail("Name at least one file") }
    let mut out = vec![];
    let mut say = |must: bool, text: String| out.push(Finding { must, text, spot: None });
    let named = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let read = s.cores.share(paths, |p| -> Result<_> {
        let x = Sample::read(p)?;
        let sound: Stereo = [x.left.to_vec(), x.right.to_vec()];
        let l = sound::loudness(&sound, x.rate)?;
        let every = (x.rate as f64 * 0.5) as usize;
        let places: Vec<usize> = (1..).map(|i| i * every).take_while(|i| *i < sound[0].len()).collect();
        Ok((sound[0].len(), x.rate, l, looped.then(|| listen::seam(&sound, x.rate, &places))))
    });
    let mut lengths: Vec<(String, usize, u32)> = vec![];
    for (p, x) in paths.iter().zip(read) {
        let n = named(p);
        let (len, rate, l, seam) = match x { Ok(x) => x, Err(e) => { say(true, e.0); continue } };
        if l.integrated <= -70.0 { say(true, format!("{n} is silent")) }
        if l.true_peak > 0.0 { say(true, format!("{n} is too loud by {:.1} dB and distorts", l.true_peak)) }
        if let Some(x) = seam { seams(&x, &n, &mut say) }
        lengths.push((n, len, rate));
    }
    if let Some((n, len, rate)) = lengths.first() {
        for (m, l, r) in &lengths[1..] {
            if r != rate { say(true, format!("{m} has {r} samples per second, {n} has {rate}")) }
            else if l != len { say(true, format!("{m} is {} samples {} than {n}, so they drift apart when they loop", l.abs_diff(*len), if l > len { "longer" } else { "shorter" })) }
        }
    }
    out.sort_by_key(|f| !f.must);
    Ok(out)
}

/// In words, for agents.
pub fn words(p: Option<&Project>, list: &[Finding]) -> String {
    if list.is_empty() { return "Nothing stands out. Whether it is good is for the user to hear".into() }
    let mut t = String::new();
    for (must, title) in [(true, "MUST BE FIXED"), (false, "WORTH A LOOK (may be meant)")] {
        let some: Vec<&Finding> = list.iter().filter(|f| f.must == must).collect();
        if some.is_empty() { continue }
        t += &format!("{title}\n");
        for f in some {
            let place = f.spot.as_ref().filter(|_| p.is_some()).map_or(String::new(), |x| format!("  [beats {} to {}{}]", num(x.from), num(x.to), if x.tracks.is_empty() { String::new() } else { format!("; tracks {}", x.tracks.iter().map(|t| t.to_string()).collect::<Vec<_>>().join(", ")) }));
            t += &format!("- {}{place}\n", f.text);
        }
    }
    t
}
