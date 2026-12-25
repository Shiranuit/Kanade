//! A song beside another piece: how loud, how wide, how lively, and where its sound lies. Only measured, nothing is taken over.

use std::fmt::Write;
use std::path::Path;

use kanade_core::{Result, fail};
use kanade_engine::{Sample, render::Stereo};
use kanade_export::listen::{REGIONS, balance, sameness};
use kanade_export::loudness;

/// What can be said about a piece in numbers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    pub seconds: f64,
    /// LUFS.
    pub loudness: f64,
    /// Between quiet and loud parts, in LU.
    pub range: f64,
    /// How far the peaks stand above the loudness, in dB. Little when everything is pressed together.
    pub punch: f64,
    /// 0 when it comes from one point, 1 when both sides have nothing in common.
    pub width: f64,
    /// For each of [`REGIONS`], in dB below the whole.
    pub tone: [f32; 7],
}

/// One thing that was compared.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub name: &'static str,
    /// What it means, for people who do not work with sound.
    pub about: &'static str,
    pub unit: &'static str,
    pub mine: f64,
    pub theirs: f64,
    /// Said when they are clearly apart.
    pub remark: Option<String>,
    /// Is it a region of the tone?
    pub tone: bool,
}

pub fn measure(sound: &Stereo, rate: u32) -> Result<Measured> {
    let l = loudness(sound, rate)?;
    if l.integrated <= -70.0 { return fail("It is silent, so there is nothing to compare") }
    Ok(Measured { seconds: sound[0].len() as f64 / rate as f64, loudness: l.integrated, range: l.range, punch: l.true_peak - l.integrated, width: 1.0 - sameness(sound) as f64, tone: balance(sound, rate) })
}

/// Reads a part of a sound file, in seconds.
pub fn read(path: &Path, part: Option<(f64, f64)>) -> Result<(Stereo, u32)> {
    let s = Sample::read(path)?;
    let (a, b) = part.unwrap_or((0.0, s.seconds()));
    let at = |x: f64| ((x.max(0.0) * s.rate as f64) as usize).min(s.len());
    if at(b) <= at(a) { return fail(format!("Nothing lies there: {} is {:.0} s long", path.file_name().unwrap_or_default().to_string_lossy(), s.seconds())) }
    Ok(([s.left[at(a)..at(b)].to_vec(), s.right[at(a)..at(b)].to_vec()], s.rate))
}

pub fn rows(mine: &Measured, theirs: &Measured) -> Vec<Row> {
    let far = |d: f64, least: f64, more: &str, less: &str| (d.abs() >= least).then(|| if d > 0.0 { more.to_owned() } else { less.to_owned() });
    let mut out = vec![];
    let mut add = |name, about, unit, m: f64, t: f64, remark| out.push(Row { name, about, unit, mine: m, theirs: t, remark, tone: false });
    add("Loudness", "How loud it is as a whole", "LUFS", mine.loudness, theirs.loudness, far(mine.loudness - theirs.loudness, 1.5, "louder", "softer"));
    add("Quiet to loud", "How far its quiet and loud parts lie apart", "LU", mine.range, theirs.range, far(mine.range - theirs.range, 3.0, "more contrast", "less contrast"));
    add("Punch", "How far beats stand out above the rest", "dB", mine.punch, theirs.punch, far(mine.punch - theirs.punch, 3.0, "more punch", "less punch"));
    add("Width", "0 % comes from one point, 100 % from all around", "%", mine.width * 100.0, theirs.width * 100.0, far(mine.width - theirs.width, 0.15, "wider", "narrower"));
    const ABOUT: [&str; 7] = ["Felt more than heard: big drums, the lowest bass", "Bass, kick, low strings", "Warmth. Too much sounds muddy", "Most melodies and voices", "Clearness, attacks, words", "Shine: cymbals, bows, breath", "Air above everything"];
    for (i, r) in REGIONS.iter().enumerate() {
        let (m, t) = (mine.tone[i] as f64, theirs.tone[i] as f64);
        // What nobody can hear beside the rest does not matter, however far apart it is.
        let remark = if m.max(t) < -45.0 { None } else { far(m - t, 3.0, &format!("more {}", r.0), &format!("less {}", r.0)) };
        out.push(Row { name: r.0, about: ABOUT[i], unit: "dB", mine: m, theirs: t, remark, tone: true });
    }
    out
}

/// In words, for agents.
pub fn words(mine: &Measured, theirs: &Measured) -> String {
    let mut t = format!("Song {:.0} s, other piece {:.0} s\nsong / other piece:", mine.seconds, theirs.seconds);
    for r in rows(mine, theirs) {
        if r.name == REGIONS[0].0 { t += "\nTone, dB below the whole:" }
        let _ = write!(t, "\n{}: {:.1} / {:.1} {}{}", r.name, r.mine, r.theirs, r.unit, r.remark.map_or(String::new(), |x| format!("  <- {x} than the other")));
    }
    t + "\nThese are measurements, not faults: another kind of piece may well differ"
}

/// Both pieces, measured.
pub struct Beside {
    pub mine: Measured,
    pub theirs: Measured,
    /// The song first.
    pub sounds: [(Stereo, u32); 2],
    pub problems: Vec<String>,
}

impl crate::Studio {
    /// Plays a song silently and measures it beside a file. `range` is in beats of the song, `part` in seconds of the file.
    pub fn beside(&self, song: kanade_core::SongId, range: Option<(f64, f64)>, change: impl FnOnce(&mut kanade_core::Project), path: &Path, part: Option<(f64, f64)>) -> Result<Beside> {
        // The file first: a wrong name is told at once.
        let (other, rate) = read(path, part)?;
        let r = self.render(song, &kanade_engine::Request { range, tail: if range.is_some() { 0.0 } else { 6.0 }, ..Default::default() }, change)?;
        let named = |what: &str, e: kanade_core::Error| kanade_core::Error(format!("{what}: {}", e.0));
        let mine = measure(&r.sound, r.rate).map_err(|e| named("The song", e))?;
        let theirs = measure(&other, rate).map_err(|e| named("The other piece", e))?;
        Ok(Beside { mine, theirs, sounds: [(r.sound, r.rate), (other, rate)], problems: r.problems })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_are_named() {
        let tone = |hz: f32, loud: f32, wide: bool| -> Stereo {
            let x = |s: f32| (0..96000).map(|i| (i as f32 / 48000.0 * std::f32::consts::TAU * hz + s).sin() * loud).collect();
            [x(0.0), x(if wide { 1.4 } else { 0.0 })]
        };
        let (low, high) = (measure(&tone(100.0, 0.5, false), 48000).unwrap(), measure(&tone(3000.0, 0.1, true), 48000).unwrap());
        let of = |l: &[Row], n: &str| l.iter().find(|r| r.name == n).unwrap().remark.clone();
        let l = rows(&low, &high);
        assert_eq!((of(&l, "bass").as_deref(), of(&l, "presence").as_deref(), of(&l, "Width").as_deref()), (Some("more bass"), Some("less presence"), Some("narrower")));
        // Beside itself nothing stands out, and regions without sound are not mentioned.
        assert!(rows(&low, &low).iter().all(|r| r.remark.is_none()) && of(&l, "air").is_none());
        assert!(measure(&[vec![0.0; 48000], vec![0.0; 48000]], 48000).is_err());
    }
}
