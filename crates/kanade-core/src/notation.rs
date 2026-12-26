//! A compact way to write music as text, handy for people and assistants alike.
//!
//! Melody: `D5:1.5 E5:.5 | F5 r:2 A5@110` — note, `:` length in beats, `@` velocity. A length is
//! kept until changed, `r` rests, `|` is only for reading, `[D4 F4 A4]:2` plays together.
//!
//! Pitch that moves: `~E5` goes on from the note before without a new beginning, sliding to E5. `D5<-2` slides in from
//! two semitones below, `D5>-1` falls away at its end, `D5:2%30` has a vibrato of 30 hundredths of a semitone. A `/` adds
//! times in beats: `<-2/.5`, `>-1/.5`, and `%30/1/6` for one that begins after a beat and turns 6 times a second.
//! `D5:4^6` begins 6 dB softer, opens and lets go again; `^-6` begins strong and sinks.
//!
//! Drums: `x..o X...` — one character per step: `X` accent, `x` normal, `o` soft, `.` rest.

use crate::theory::parse_note;
use crate::{Bend, Note, Result, fail};

pub fn melody(text: &str, start: f64, velocity: u8) -> Result<(Vec<Note>, f64)> {
    let (mut notes, mut at, mut length) = (vec![], start, 1.0);
    let mut rest = text.trim();
    while !rest.is_empty() {
        let end = if rest.trim_start_matches('~').starts_with('[') {
            let close = rest.find(']').ok_or_else(|| crate::Error(format!("Missing ] in \"{rest}\"")))?;
            close + rest[close..].find(char::is_whitespace).unwrap_or(rest.len() - close)
        } else {
            rest.find(char::is_whitespace).unwrap_or(rest.len())
        };
        let word = &rest[..end];
        rest = rest[end..].trim_start();
        if word.chars().all(|c| c == '|') {
            continue;
        }
        let number = |s: &str| s.parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0).ok_or_else(|| crate::Error(format!("\"{s}\" in \"{word}\" is not a number")));
        let (joined, plain) = match word.strip_prefix('~') { Some(w) => (true, w), None => (false, word) };
        let from = plain.find(']').unwrap_or(0);
        let signs = |c: char| c == ':' || c == '@' || crate::bend::SIGNS.contains(&c);
        let mut tail = plain[from..].find(signs).map_or("", |i| &plain[from + i..]);
        let name = &plain[..plain.len() - tail.len()];
        let (mut vel, mut bend) = (velocity, Bend { joined, ..Bend::default() });
        while let Some(sign) = tail.chars().next() {
            let end = tail[1..].find(signs).map_or(tail.len(), |i| i + 1);
            let value = &tail[1..end];
            match sign {
                ':' => length = number(value)?,
                '@' => vel = number(value)?.clamp(1.0, 127.0) as u8,
                _ => bend.read(sign, value)?,
            }
            tail = &tail[end..];
        }
        if length <= 0.0 {
            return fail(format!("\"{word}\" needs a length above zero"));
        }
        if !matches!(name, "r" | "R" | "-") {
            for n in name.trim_matches(['[', ']']).split_whitespace() {
                notes.push(Note { bend, ..Note::new(at, length, parse_note(n)?, vel) });
            }
        }
        at += length;
    }
    Ok((notes, at - start))
}

pub fn steps(text: &str, start: f64, step: f64, pitch: u8, velocity: u8) -> Result<(Vec<Note>, f64)> {
    let (mut notes, mut n) = (vec![], 0);
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '|') {
        let scale = match c {
            'X' => 1.2,
            'x' => 1.0,
            'o' => 0.6,
            '.' | '-' => 0.0,
            _ => return fail(format!("'{c}' is not a step. Use X, x, o and .")),
        };
        if scale > 0.0 {
            let velocity = (velocity as f32 * scale).clamp(1.0, 127.0) as u8;
            notes.push(Note::new(start + n as f64 * step, step, pitch, velocity));
        }
        n += 1;
    }
    Ok((notes, n as f64 * step))
}
