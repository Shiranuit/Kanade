//! A compact way to write music as text, handy for people and assistants alike.
//!
//! Melody: `D5:1.5 E5:.5 | F5 r:2 A5@110` — note, `:` length in beats, `@` velocity. A length is
//! kept until changed, `r` rests, `|` is only for reading, `[D4 F4 A4]:2` plays together.
//!
//! Drums: `x..o X...` — one character per step: `X` accent, `x` normal, `o` soft, `.` rest.

use crate::theory::parse_note;
use crate::{Id, Note, Result, fail};

pub fn melody(text: &str, channel: Id, start: f64, velocity: u8) -> Result<(Vec<Note>, f64)> {
    let (mut notes, mut at, mut length) = (vec![], start, 1.0);
    let mut rest = text.trim();
    while !rest.is_empty() {
        let end = if rest.starts_with('[') {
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
        let (word_, vel) = match word.rsplit_once('@') {
            Some((w, v)) => (w, number(v)?.clamp(1.0, 127.0) as u8),
            None => (word, velocity),
        };
        let name = match word_.rsplit_once(':') {
            Some((w, l)) => {
                length = number(l)?;
                w
            }
            None => word_,
        };
        if length <= 0.0 {
            return fail(format!("\"{word}\" needs a length above zero"));
        }
        if !matches!(name, "r" | "R" | "-") {
            for n in name.trim_matches(['[', ']']).split_whitespace() {
                notes.push(Note { channel, start: at, length, pitch: parse_note(n)?, velocity: vel });
            }
        }
        at += length;
    }
    Ok((notes, at - start))
}

pub fn steps(text: &str, channel: Id, start: f64, step: f64, pitch: u8, velocity: u8) -> Result<(Vec<Note>, f64)> {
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
            notes.push(Note { channel, start: start + n as f64 * step, length: step, pitch, velocity });
        }
        n += 1;
    }
    Ok((notes, n as f64 * step))
}
