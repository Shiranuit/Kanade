//! How a note moves while it sounds: slides, falls and vibrato, and how it swells.

use std::fmt::Write;

use serde::{Deserialize, Serialize};

use crate::{Error, Note, Result};

fn zero(x: &f32) -> bool {
    *x == 0.0
}

/// All zero: the note stays where it is. Times of 0 mean what is usual.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Bend {
    /// Goes on from the note before it without a new beginning, sliding from its pitch.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub joined: bool,
    /// Begins this many semitones away and slides to the note...
    #[serde(skip_serializing_if = "zero")]
    pub from: f32,
    /// ...within this many beats.
    #[serde(skip_serializing_if = "zero")]
    pub slide: f32,
    /// Leaves the note at its end for one this many semitones away...
    #[serde(skip_serializing_if = "zero")]
    pub to: f32,
    /// ...during this many beats.
    #[serde(skip_serializing_if = "zero")]
    pub fall: f32,
    /// Hundredths of a semitone up and down.
    #[serde(skip_serializing_if = "zero")]
    pub vibrato: f32,
    /// Beats before vibrato begins.
    #[serde(skip_serializing_if = "zero")]
    pub delay: f32,
    /// Turns per second.
    #[serde(skip_serializing_if = "zero")]
    pub speed: f32,
    /// Begins this many dB softer, opens, and lets go again. Below 0 it begins at full strength and sinks by so many.
    #[serde(skip_serializing_if = "zero")]
    pub swell: f32,
}

pub const SPEED: f32 = 5.3;
/// What a slide in, a fall, vibrato and a swell are written with.
pub const SIGNS: [char; 4] = ['<', '>', '%', '^'];
/// Notes this close, in beats, can be joined.
pub const GAP: f64 = 0.12;

/// The pitch of one note over time, in whatever unit of time was asked for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Curve {
    /// Semitones above the pitch that is played.
    pub base: f32,
    from: f32,
    slide: f32,
    to: f32,
    fall: f32,
    depth: f32,
    delay: f32,
    /// Radians per unit of time, and how long vibrato takes to grow.
    turn: f32,
    grow: f32,
    length: f32,
    swell: f32,
    /// It went on from another note.
    joined: bool,
    /// Differs from note to note, so that no vibrato is like another.
    turned: f32,
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Bend {
    pub fn none(&self) -> bool {
        *self == Self::default()
    }

    /// `before` is the pitch it slides from when joined, above this note. `beat` and `second` say how many units of time these last.
    pub fn curve(&self, length: f64, before: Option<f32>, beat: f64, second: f64) -> Curve {
        let time = |given: f32, usual: f64| ((if given > 0.0 { given as f64 } else { usual }).min(length) * beat) as f32;
        Curve {
            base: 0.0,
            from: before.unwrap_or(self.from),
            // Going on to the next note is a finger set down, quicker than a slide that is meant to be heard.
            slide: time(self.slide, (if before.is_some() { 0.045 } else { 0.12 } * second / beat).min(length / 2.0)),
            to: self.to,
            fall: time(self.fall, (0.25 * second / beat).min(length / 2.0)),
            depth: self.vibrato / 100.0,
            delay: (self.delay as f64 * beat) as f32,
            turn: ((if self.speed > 0.0 { self.speed } else { SPEED }) as f64 * std::f64::consts::TAU / second) as f32,
            grow: (0.35 * second) as f32,
            length: (length * beat) as f32,
            swell: self.swell,
            joined: before.is_some(),
            turned: (length * 7.3 + self.vibrato as f64 * 1.7 + self.speed as f64 * 11.0 + self.delay as f64 * 5.1).rem_euclid(1.0) as f32 * std::f32::consts::TAU,
        }
    }

    pub fn check(&self) -> Result<()> {
        let ok = |x: f32, lo: f32, hi: f32, what: &str| if (lo..=hi).contains(&x) { Ok(()) } else { Err(Error(format!("{what} must be from {lo} to {hi}"))) };
        ok(self.from, -24.0, 24.0, "`from`")?;
        ok(self.to, -24.0, 24.0, "`to`")?;
        ok(self.vibrato, 0.0, 400.0, "`vibrato`")?;
        ok(self.speed, 0.0, 20.0, "`speed`")?;
        ok(self.swell, -40.0, 40.0, "`swell`")?;
        for (x, what) in [(self.slide, "`slide`"), (self.fall, "`fall`"), (self.delay, "`delay`")] { ok(x, 0.0, 1000.0, what)? }
        Ok(())
    }

    /// What stands behind a note in text: `<-2/.5` comes from two semitones below within half a beat, `>-1/.5` falls away
    /// at the end, `%30/1/6` is a vibrato of 30 hundredths that begins after a beat and turns 6 times a second,
    /// `^6` begins 6 dB softer, opens and lets go, `^-6` sinks by 6 dB.
    /// Being joined, `~` before the note, is not told here.
    pub fn text(&self) -> String {
        let mut t = String::new();
        let mut row = |sign: char, l: &[f32]| {
            let Some(last) = l.iter().rposition(|x| *x != 0.0) else { return };
            t.push(sign);
            for (i, x) in l[..=last].iter().enumerate() {
                let _ = write!(t, "{}{x}", if i > 0 { "/" } else { "" });
            }
        };
        row('<', &[self.from, self.slide]);
        row('>', &[self.to, self.fall]);
        row('%', &[self.vibrato, self.delay, self.speed]);
        row('^', &[self.swell]);
        t
    }

    /// Reads one of the four marks, without its sign.
    pub fn read(&mut self, sign: char, text: &str) -> Result<()> {
        let bad = || Error(format!("\"{sign}{text}\" is not understood. Write `<-2/.5` to slide in, `>-1/.5` to fall away, `%30/1/6` for vibrato, `^6` to swell"));
        let l = text.split('/').map(|x| x.parse::<f32>().ok().filter(|x| x.is_finite())).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
        let at = |i: usize| l.get(i).copied().unwrap_or(0.0);
        if l.len() > match sign { '%' => 3, '^' => 1, _ => 2 } { return Err(bad()) }
        match sign {
            '<' => (self.from, self.slide) = (at(0), at(1)),
            '>' => (self.to, self.fall) = (at(0), at(1)),
            '^' => self.swell = at(0),
            _ => (self.vibrato, self.delay, self.speed) = (at(0), at(1), at(2)),
        }
        self.check()
    }

    /// The whole of it as one word, as it stands in files.
    pub fn word(&self) -> String {
        format!("{}{}", if self.joined { "~" } else { "" }, self.text())
    }
    pub fn from_word(text: &str) -> Result<Self> {
        let mut b = Self::default();
        let mut rest = text;
        if let Some(r) = rest.strip_prefix('~') { (b.joined, rest) = (true, r) }
        while let Some(sign) = rest.chars().next() {
            if !SIGNS.contains(&sign) { return Err(Error(format!("\"{text}\" does not say how a note bends"))) }
            let end = rest[1..].find(SIGNS).map_or(rest.len(), |i| i + 1);
            b.read(sign, &rest[1..end])?;
            rest = &rest[end..];
        }
        Ok(b)
    }
}

impl Curve {
    /// Semitones above the pitch that is played, `x` after the note begins.
    pub fn at(&self, x: f32) -> f32 {
        let mut y = self.base;
        // Slides begin quickly and settle, falls begin slowly and drop.
        if self.from != 0.0 && x < self.slide { y += self.from * self.off(x) }
        if self.to != 0.0 { y += self.to * self.gone(x) }
        if let Some((much, angle)) = self.waver(x) { y += self.depth * much * (angle.sin() + 0.15 * (angle * 0.21 + self.turned).sin()) }
        y
    }
    /// How much of the slide is left, from 1 to 0.
    fn off(&self, x: f32) -> f32 {
        1.0 - smooth((x / self.slide.max(1e-6)).clamp(0.0, 1.0).powf(0.65))
    }
    /// How far the fall has come, from 0 to 1.
    fn gone(&self, x: f32) -> f32 {
        smooth(((x - self.length + self.fall) / self.fall.max(1e-6)).clamp(0.0, 1.0).powf(1.5))
    }
    /// How deep vibrato is now, and where it is in its turn. Nobody keeps it even: speed and depth wander, it takes its time
    /// to grow, longer on longer notes, and calms down before the end.
    fn waver(&self, x: f32) -> Option<(f32, f32)> {
        let u = x - self.delay;
        if self.depth <= 0.0 || u <= 0.0 || x >= self.length { return None }
        let (long, w, a) = ((self.length - self.delay).max(1e-6), u * self.turn, self.turned);
        let grow = (long * 0.45).clamp(self.grow, self.grow * 3.0);
        let much = smooth(u / grow) * smooth((self.length - x) / (long * 0.22).max(self.grow * 0.2)) * (0.82 + 0.18 * (w * 0.19 + a * 2.0).sin());
        Some((much, w + 0.9 * (w * 0.13 + a).sin() - 0.9 * a.sin() + 0.35 * (w * 0.31 + a * 3.0).sin() - 0.35 * (a * 3.0).sin()))
    }
    /// How loud it is beside its full strength, in dB, never above 0. Breath and bow move together with the pitch: a slide
    /// from below speaks softly at first, a fall runs out of air, and vibrato is heard as much in loudness as in pitch.
    pub fn level(&self, x: f32) -> f32 {
        let mut y = 0.0;
        if self.swell != 0.0 {
            let u = (x / self.length.max(1e-6)).clamp(0.0, 1.0);
            // One that goes on from another does not begin again.
            let open = if self.joined { 1.0 } else { smooth(u / 0.4) };
            y -= if self.swell > 0.0 { self.swell * (1.0 - open * smooth((1.0 - u) / 0.5)) } else { -self.swell * u };
        }
        if self.from != 0.0 && x < self.slide {
            y -= if self.joined { 2.0 * (std::f32::consts::PI * x / self.slide.max(1e-6)).sin().max(0.0) } else { 2.0 * self.from.abs().min(2.0) * self.off(x) }
        }
        if self.to != 0.0 { y -= 9.0 * self.gone(x) }
        if let Some((much, angle)) = self.waver(x) { y -= (self.depth * 7.0).min(3.0) * much * (0.5 - 0.5 * (angle + 0.4).sin()) }
        y
    }
    pub fn scaled(mut self, by: f32) -> Self {
        for x in [&mut self.base, &mut self.from, &mut self.to, &mut self.depth] { *x *= by }
        self
    }
}

/// The note that a joined one goes on from: the last that ends about where it begins, or still sounds. The nearest in pitch wins.
pub fn before<'a>(n: &Note, all: impl Iterator<Item = &'a Note>) -> Option<&'a Note> {
    all.filter(|o| o.start < n.start - 1e-6 && o.end() > n.start - GAP && !std::ptr::eq(*o, n))
        .min_by(|a, b| {
            let far = |o: &Note| ((o.end() - n.start).abs() > GAP, o.pitch.abs_diff(n.pitch));
            far(a).cmp(&far(b)).then(b.start.total_cmp(&a.start))
        })
}
