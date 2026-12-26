//! How loud and how near the tracks are compared with each other, and how a song moves from section to section.

use std::fmt::Write;

use kanade_core::{Author, Effect, EffectKind, Id, MASTER, Project, Result, Send, SongId, Source, Target, fail};
use kanade_engine::Request;
use kanade_engine::render::Stereo;
use kanade_export::loudness;

use crate::beside::{Measured, measure};

/// A send this loud puts a track as far away as it gets: its echo is as loud as itself.
const FAR: f32 = 0.0;
/// The softest send that still can be heard. Below it, a track stands right in front.
const NEAR: f32 = -30.0;

/// How a track stands among the others.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub track: Id,
    pub name: String,
    /// While it plays, in LUFS. None when it is silent.
    pub loudness: Option<f64>,
    /// 0 is right in front, 1 far away.
    pub far: f32,
}

/// What is wished for a track.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Wish {
    pub track: Id,
    /// dB compared with the track the others are measured by.
    pub level: Option<f32>,
    /// 0 is right in front, 1 far away.
    pub far: Option<f32>,
}

/// What became of a wish.
#[derive(Debug, Clone, PartialEq)]
pub struct Moved {
    pub track: Id,
    /// How much its fader moved, in dB.
    pub by: f32,
    /// How far it stands now.
    pub far: Option<f32>,
    pub remark: Option<String>,
}

/// The shared track whose echo makes things far: one with a reverb, the one most tracks use already first.
pub fn hall(p: &Project) -> Option<Id> {
    let used = |id: Id| p.tracks.iter().filter(|t| t.sends.iter().any(|s| s.to == id)).count();
    let echo = |e: &Effect| e.enabled && match &*e.kind { EffectKind::Reverb { .. } => true, EffectKind::Plugin(r) => r.name.to_lowercase().contains("verb"), _ => false };
    p.tracks.iter().filter(|t| t.is_bus() && t.id != MASTER && t.effects.iter().any(echo)).max_by_key(|t| used(t.id)).map(|t| t.id)
}

pub fn far_of(send: Option<f32>) -> f32 {
    send.map_or(0.0, |db| ((db - NEAR) / (FAR - NEAR)).clamp(0.0, 1.0))
}

/// The send for a distance, or none for what stands in front.
pub fn send_for(far: f32) -> Option<f32> {
    (far > 0.005).then(|| NEAR + far.clamp(0.0, 1.0) * (FAR - NEAR))
}

/// Puts a track nearer or further away. Makes a hall when there is none yet.
pub fn set_far(p: &mut Project, track: Id, far: f32) -> Result<()> {
    if p.track(track)?.is_bus() { return fail(format!("{} is a shared track, so it stands neither near nor far", p.track(track)?.name)) }
    let to = match (hall(p), send_for(far)) {
        (Some(h), _) => h,
        (None, None) => return Ok(()),
        (None, Some(_)) => {
            let id = p.add_track(&p.free_name("Hall"), Source::Bus);
            p.add_effect(id, EffectKind::preset("reverb").unwrap_or(EffectKind::Saturator { drive_db: 0.0 }), None)?;
            id
        }
    };
    let new = send_for(far);
    let t = p.track_mut(track)?;
    let old = t.sends.iter().find(|s| s.to == to).map(|s| s.gain_db);
    t.sends.retain(|s| s.to != to);
    let target = Target::SendGain { track, to };
    match new {
        Some(gain_db) => {
            t.sends.push(Send { to, gain_db });
            // A moving echo goes along.
            if let Some(old) = old { p.automation.iter_mut().filter(|a| a.target == target).flat_map(|a| &mut a.points).for_each(|x| x.1 += gain_db - old) }
        }
        None => p.automation.retain(|a| a.target != target),
    }
    Ok(())
}

/// Moves faders so that each track is as loud as wished compared with `by`, whose own fader stays where it is.
pub fn arrange(p: &mut Project, places: &[Place], by: Id, wishes: &[Wish]) -> Result<Vec<Moved>> {
    let heard = |id: Id| places.iter().find(|x| x.track == id).and_then(|x| x.loudness);
    let Some(zero) = heard(by).or_else(|| wishes.iter().all(|w| w.level.is_none()).then_some(0.0)) else { return fail(format!("{} is silent, so nothing can be measured by it", p.track(by)?.name)) };
    let mut out = vec![];
    for w in wishes {
        let name = p.track(w.track)?.name.clone();
        let mut m = Moved { track: w.track, by: 0.0, far: w.far, remark: None };
        match (w.level, heard(w.track)) {
            (Some(l), _) if !l.is_finite() => return fail("Levels must be numbers"),
            (Some(_), None) => m.remark = Some(format!("{name} plays nothing here, so its level stays")),
            (Some(l), Some(now)) => {
                let old = p.track(w.track)?.gain_db;
                let wish = old + (zero + l as f64 - now) as f32;
                // Rounded, as nobody hears a tenth.
                let new = (wish.clamp(-60.0, 24.0) * 10.0).round() / 10.0;
                if wish > 24.05 { m.remark = Some(format!("{name} is {:.0} dB short of it even with its fader all the way up. Its instrument is very soft, or its notes are", wish - 24.0)) }
                m.by = new - old;
                p.set_level(w.track, new)?;
            }
            (None, _) => {}
        }
        if let Some(f) = w.far { set_far(p, w.track, f.clamp(0.0, 1.0))? }
        out.push(m);
    }
    Ok(out)
}

/// The track that others are measured by when none is named: of those wished loudest, the one that is loudest already.
pub fn leader(places: &[Place], wishes: &[Wish]) -> Option<Id> {
    let loud = |id: Id| places.iter().find(|p| p.track == id).and_then(|p| p.loudness).unwrap_or(-200.0);
    let level = |w: &Wish| w.level.unwrap_or(f32::NEG_INFINITY);
    wishes.iter().filter(|w| w.level.is_some() && loud(w.track) > -200.0).max_by(|a, b| level(a).total_cmp(&level(b)).then(loud(a.track).total_cmp(&loud(b.track)))).map(|w| w.track)
        .or_else(|| places.iter().filter(|p| p.loudness.is_some()).max_by(|a, b| a.loudness.unwrap_or(-200.0).total_cmp(&b.loudness.unwrap_or(-200.0))).map(|p| p.track))
}

/// A section of a song, measured.
#[derive(Debug, Clone, PartialEq)]
pub struct Scenery {
    pub name: String,
    pub from: f64,
    pub to: f64,
    /// None when it is silent.
    pub sound: Option<Measured>,
    /// Tracks that play notes or recordings in it.
    pub playing: usize,
}

/// Share of deep, middle and high sound, in dB below the whole.
pub fn thirds(m: &Measured) -> [f32; 3] {
    let sum = |r: &[f32]| 10.0 * r.iter().map(|x| 10f32.powf(x / 10.0)).sum::<f32>().max(1e-10).log10();
    [sum(&m.tone[..2]), sum(&m.tone[2..4]), sum(&m.tone[4..])]
}

/// What stands out about how sections follow each other.
pub fn remarks(l: &[Scenery]) -> Vec<String> {
    let mut out = vec![];
    for w in l.windows(2) {
        let (Some(a), Some(b)) = (&w[0].sound, &w[1].sound) else { continue };
        let loud = (a.loudness - b.loudness).abs();
        let tone = thirds(a).iter().zip(thirds(b)).map(|(x, y)| (x - y).abs()).filter(|d| d.is_finite()).fold(0f32, f32::max);
        if loud < 1.0 && tone < 2.0 && (a.width - b.width).abs() < 0.1 && w[0].playing.abs_diff(w[1].playing) < 2 { out.push(format!("{} and {} sound much the same: as loud, as bright, as wide and as full", w[0].name, w[1].name)) }
    }
    let known: Vec<(&str, f64)> = l.iter().filter_map(|x| Some((x.name.as_str(), x.sound.as_ref()?.loudness))).collect();
    if let (Some(hi), Some(lo)) = (known.iter().max_by(|a, b| a.1.total_cmp(&b.1)), known.iter().min_by(|a, b| a.1.total_cmp(&b.1))) && known.len() > 1 {
        out.push(format!("{} is the loudest, {:.1} dB above {}, the softest", hi.0, hi.1 - lo.1, lo.0));
    }
    out
}

/// The table, for agents.
pub fn table(l: &[Scenery]) -> String {
    let mut t = "section, beats: loudness in LUFS (change from the one before); quiet to loud; deep / middle / high in dB below the whole; width; tracks playing".to_owned();
    let mut before: Option<f64> = None;
    for x in l {
        let _ = write!(t, "\n{}, {} to {}: ", x.name, crate::text::num(x.from), crate::text::num(x.to));
        let Some(m) = &x.sound else { t += "SILENT"; before = None; continue };
        let [a, b, c] = thirds(m);
        let _ = write!(t, "{:.1}{}; {:.0} LU; {a:.0} / {b:.0} / {c:.0}; {:.0} %; {}", m.loudness, before.map_or(String::new(), |b| format!(" ({:+.1})", m.loudness - b)), m.range, m.width * 100.0, x.playing);
        before = Some(m.loudness);
    }
    for r in remarks(l) { let _ = write!(t, "\n- {r}"); }
    t
}

/// How loud every track is in each section, beside the one that leads there.
pub fn by_section(p: &Project, against: Option<Id>, places: impl Fn((f64, f64)) -> Result<Vec<Place>>) -> Result<String> {
    let sections = p.sections();
    if sections.is_empty() { return fail("The song has no sections yet. Set markers with song_change") }
    let mut rows: Vec<(String, Vec<String>)> = vec![];
    let mut leads = vec![];
    for (i, m) in sections.iter().enumerate() {
        let l = places((m.from, m.to))?;
        let lead = against.filter(|x| l.iter().any(|p| p.track == *x && p.loudness.is_some())).or_else(|| leader(&l, &[]));
        let zero = l.iter().find(|x| Some(x.track) == lead).and_then(|x| x.loudness);
        leads.push(zero.map_or("silent".into(), |z| format!("{z:.1}")));
        for (k, x) in l.iter().enumerate() {
            if i == 0 { rows.push((x.name.clone(), vec![])) }
            let Some(row) = rows.get_mut(k) else { continue };
            row.1.push(match (x.loudness, zero) { (Some(_), Some(_)) if Some(x.track) == lead => "leads".into(), (Some(v), Some(z)) => format!("{:+.0}", v - z), _ => String::new() });
        }
    }
    let wide = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0).max(12);
    let mut t = format!("Decibels beside the track that leads in each section; empty where it is silent\n{:wide$}", "");
    let short = |n: &str| n.chars().take(10).collect::<String>();
    for m in &sections { t += &format!(" {:>10}", short(&m.name)) }
    t += &format!("\n{:wide$}", "leader, LUFS");
    for l in &leads { t += &format!(" {l:>10}") }
    for (n, l) in rows.iter().filter(|r| r.1.iter().any(|x| !x.is_empty())) {
        t += &format!("\n{n:wide$}");
        for x in l { t += &format!(" {x:>10}") }
    }
    Ok(t)
}

/// Seconds from the beginning of a recording to its loudest moment, as it is played.
pub fn loudest_at(s: &kanade_engine::Sample, semitones: f32, reverse: bool) -> f64 {
    let n = (s.rate as usize / 200).max(1);
    let power = |i: usize| s.left[i * n..((i + 1) * n).min(s.len())].iter().chain(&s.right[i * n..((i + 1) * n).min(s.len())]).map(|x| x * x).sum::<f32>();
    let count = s.len() / n;
    let most = (0..count).map(power).fold(0f32, f32::max);
    // Where the blow begins, not the middle of its loudest wave.
    let mut order: Box<dyn Iterator<Item = usize>> = if reverse { Box::new((0..count).rev()) } else { Box::new(0..count) };
    let i = order.find(|i| power(*i) >= most * 0.9).unwrap_or(0);
    let at = (i * n) as f64 / s.rate as f64;
    (if reverse { s.seconds() - at - n as f64 / s.rate as f64 } else { at }).max(0.0) / 2f64.powf(semitones as f64 / 12.0)
}

/// Where a recording must begin so that its loudest moment falls on a beat, when `offset` beats of it are skipped.
pub fn begin_for(p: &Project, beat: f64, loudest: f64, offset: f64) -> Result<f64> {
    let clock = p.clock();
    let mut start = beat;
    // What is skipped lasts longer or shorter where the tempo differs, so it is approached.
    for _ in 0..8 { start = clock.beat((clock.seconds(beat) - loudest + clock.seconds(start + offset) - clock.seconds(start)).max(0.0)) }
    if clock.seconds(beat) + clock.seconds(start + offset) - clock.seconds(start) < loudest - 0.01 { return fail(format!("Its loudest moment comes after {loudest:.1} s, which is before the song begins when it should fall on beat {}. Skip some of it with `offset`", crate::text::num(beat))) }
    if start > beat + 1e-6 { return fail("The loudest moment lies in the part that is skipped") }
    Ok(start)
}

fn cut(sound: &Stereo, a: usize, b: usize) -> Stereo {
    let n = sound[0].len();
    [0, 1].map(|c| sound[c][a.min(n)..b.min(n)].to_vec())
}

impl crate::Studio {
    /// How loud and how near every track is, without playing the song aloud. `range` is in beats.
    pub fn places(&self, song: SongId, range: Option<(f64, f64)>) -> Result<Vec<Place>> {
        let p = self.song(song)?.project();
        let ids: Vec<Id> = p.rows().map(|t| t.id).collect();
        if ids.is_empty() { return fail("The song has no tracks yet") }
        // Muted and hidden tracks are measured as if they were heard, so that their level is right once they are.
        let r = self.render(song, &Request { range, tail: 0.5, stems: ids, ..Default::default() }, |p| { p.tracks.iter_mut().for_each(|t| (t.mute, t.solo) = (false, false)); p.layers.iter_mut().for_each(|l| (l.mute, l.solo) = (false, false)); })?;
        let hall = hall(&p);
        let l = self.cores.share(&r.stems, |x| loudness(&x.1, r.rate));
        r.stems.iter().zip(l).map(|((id, _), l)| {
            let t = p.track(*id)?;
            Ok(Place { track: *id, name: t.name.clone(), loudness: Some(l?.integrated).filter(|l| *l > -70.0), far: far_of(t.sends.iter().find(|s| Some(s.to) == hall).map(|s| s.gain_db)) })
        }).collect()
    }

    /// Measures all tracks, then sets their levels and echo as wished. Returns the track they were measured by and what moved.
    pub fn balance(&self, song: SongId, range: Option<(f64, f64)>, by: Option<Id>, wishes: &[Wish], author: &Author) -> Result<(Id, Vec<Moved>)> {
        if wishes.is_empty() { return fail("Say for at least one track how loud or how far it should be") }
        let places = if wishes.iter().any(|w| w.level.is_some()) { self.places(song, range)? } else { vec![] };
        let by = match by.or_else(|| leader(&places, wishes)) { Some(b) => b, None => wishes[0].track };
        let moved = self.edit(song, author, "Balance the tracks", |p| arrange(p, &places, by, wishes))?;
        Ok((by, moved))
    }

    /// Each section of a song, measured on its own.
    pub fn scenery(&self, song: SongId) -> Result<Vec<Scenery>> {
        let p = self.song(song)?.project();
        let sections = p.sections();
        if sections.is_empty() { return fail("The song has no sections yet. Set markers first") }
        let r = self.render(song, &Request { tail: 0.0, ..Default::default() }, |_| ())?;
        let clock = p.clock();
        let at = |beat: f64| (clock.seconds(beat) * r.rate as f64).round() as usize;
        let sounds = self.cores.share(&sections, |x| measure(&cut(&r.sound, at(x.from), at(x.to)), r.rate).ok());
        Ok(sections.into_iter().zip(sounds).map(|(x, sound)| {
            let mut playing: Vec<Id> = p.clips.iter().filter(|c| !c.mute && c.start < x.to - 1e-6 && c.end() > x.from + 1e-6).map(|c| c.track).filter(|t| p.track(*t).is_ok_and(|t| !t.mute)).collect();
            playing.sort();
            playing.dedup();
            Scenery { name: x.name, from: x.from, to: x.to, sound, playing: playing.len() }
        }).collect())
    }
}
