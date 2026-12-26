//! How the pitch of a note moves while it sounds: slides, falls and vibrato.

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
}

pub const SPEED: f32 = 5.3;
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
            slide: time(self.slide, (0.12 * second / beat).min(length / 2.0)),
            to: self.to,
            fall: time(self.fall, (0.25 * second / beat).min(length / 2.0)),
            depth: self.vibrato / 100.0,
            delay: (self.delay as f64 * beat) as f32,
            turn: ((if self.speed > 0.0 { self.speed } else { SPEED }) as f64 * std::f64::consts::TAU / second) as f32,
            grow: (0.35 * second) as f32,
            length: (length * beat) as f32,
        }
    }

    pub fn check(&self) -> Result<()> {
        let ok = |x: f32, lo: f32, hi: f32, what: &str| if (lo..=hi).contains(&x) { Ok(()) } else { Err(Error(format!("{what} must be from {lo} to {hi}"))) };
        ok(self.from, -24.0, 24.0, "`from`")?;
        ok(self.to, -24.0, 24.0, "`to`")?;
        ok(self.vibrato, 0.0, 400.0, "`vibrato`")?;
        ok(self.speed, 0.0, 20.0, "`speed`")?;
        for (x, what) in [(self.slide, "`slide`"), (self.fall, "`fall`"), (self.delay, "`delay`")] { ok(x, 0.0, 1000.0, what)? }
        Ok(())
    }

    /// What stands behind a note in text: `<-2/.5` comes from two semitones below within half a beat, `>-1/.5` falls away
    /// at the end, `%30/1/6` is a vibrato of 30 hundredths that begins after a beat and turns 6 times a second.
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
        t
    }

    /// Reads one of the three marks, without its sign.
    pub fn read(&mut self, sign: char, text: &str) -> Result<()> {
        let bad = || Error(format!("\"{sign}{text}\" is not understood. Write `<-2/.5` to slide in, `>-1/.5` to fall away, `%30/1/6` for vibrato"));
        let l = text.split('/').map(|x| x.parse::<f32>().ok().filter(|x| x.is_finite())).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
        let at = |i: usize| l.get(i).copied().unwrap_or(0.0);
        if l.len() > if sign == '%' { 3 } else { 2 } { return Err(bad()) }
        match sign {
            '<' => (self.from, self.slide) = (at(0), at(1)),
            '>' => (self.to, self.fall) = (at(0), at(1)),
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
            if !"<>%".contains(sign) { return Err(Error(format!("\"{text}\" does not say how a note bends"))) }
            let end = rest[1..].find(['<', '>', '%']).map_or(rest.len(), |i| i + 1);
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
        if self.from != 0.0 && x < self.slide { y += self.from * (1.0 - smooth(x / self.slide.max(1e-6))) }
        if self.to != 0.0 { y += self.to * smooth((x - self.length + self.fall) / self.fall.max(1e-6)) }
        if self.depth > 0.0 && x > self.delay {
            let u = x - self.delay;
            // It grows, and is gone by the end, so that nothing jumps.
            let much = (u / self.grow).min(1.0) * ((self.length - x) / (self.grow * 0.2)).clamp(0.0, 1.0);
            y += self.depth * much * (u * self.turn).sin();
        }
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
