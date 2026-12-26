//! The calculations in patches: reading them, changing them and writing them down again.

use std::fmt::Write;
use std::ops::Range;

use serde::{Deserialize, Serialize};

/// A number, or a calculation written as text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Formula {
    Number(f32),
    Text(String),
}

impl Default for Formula {
    fn default() -> Self {
        Self::Number(0.0)
    }
}

impl From<f32> for Formula {
    fn from(x: f32) -> Self {
        Self::Number(x)
    }
}
impl From<&str> for Formula {
    fn from(t: &str) -> Self {
        Self::read(t)
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Word {
    Number(f32),
    Name(String),
    Sign(char),
}

/// A calculation, taken apart. Numbers keep the way they were written.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Tree {
    Number(f32, String),
    Name(String),
    Call(String, Vec<Tree>),
    Minus(Box<Tree>),
    Two(char, Box<Tree>, Box<Tree>),
}

fn split(t: &str) -> Result<Vec<(Range<usize>, Word)>, String> {
    let c = t.as_bytes();
    let (mut i, mut out) = (0, vec![]);
    while i < c.len() {
        let from = i;
        match c[i] {
            x if x.is_ascii_whitespace() => i += 1,
            x if x.is_ascii_digit() || x == b'.' => {
                while i < c.len() && (c[i].is_ascii_digit() || c[i] == b'.' || (matches!(c[i], b'e' | b'E') && c.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == b'-'))) {
                    i += if matches!(c[i], b'e' | b'E') { 2 } else { 1 };
                }
                i = i.min(c.len());
                let s = &t[from..i];
                out.push((from..i, Word::Number(s.parse::<f32>().ok().filter(|x| x.is_finite()).ok_or(format!("\"{s}\" is no number"))?)));
            }
            x if x.is_ascii_alphabetic() || x == b'_' => {
                // One side of a part is written `pad.left`.
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == b'_' || (c[i] == b'.' && c.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic()))) { i += 1 }
                out.push((from..i, Word::Name(t[from..i].to_owned())));
            }
            x if b"+-*/^(),<>".contains(&x) => { i += 1; out.push((from..i, Word::Sign(x as char))) }
            _ => return Err(format!("\"{}\" has no meaning in \"{t}\"", t[i..].chars().next().unwrap_or(' '))),
        }
    }
    Ok(out)
}

struct Reader<'a> {
    words: &'a [(Range<usize>, Word)],
    at: usize,
    text: &'a str,
    deep: usize,
}

type Read = Result<Tree, String>;

impl Reader<'_> {
    fn wrong<T>(&self) -> Result<T, String> {
        let near = match self.words.get(self.at) { Some((r, _)) => format!("\"{}\"", &self.text[r.clone()]), None => "the end".into() };
        Err(format!("\"{}\" makes no sense at {near}", self.text))
    }
    fn sign(&mut self, all: &str) -> Option<char> {
        match self.words.get(self.at) { Some((_, Word::Sign(c))) if all.contains(*c) => { self.at += 1; Some(*c) } _ => None }
    }
    fn deeper(&mut self) -> Result<(), String> {
        self.deep += 1;
        if self.deep > 60 { Err("too many brackets".into()) } else { Ok(()) }
    }
    fn row(&mut self, signs: &str, next: fn(&mut Self) -> Read) -> Read {
        let mut a = next(self)?;
        while let Some(c) = self.sign(signs) { a = Tree::Two(c, a.into(), next(self)?.into()) }
        Ok(a)
    }
    fn all(&mut self) -> Read {
        self.deeper()?;
        let a = self.row("<>", |r| r.row("+-", |r| r.row("*/", Self::signed)))?;
        self.deep -= 1;
        Ok(a)
    }
    fn signed(&mut self) -> Read {
        let mut minus = false;
        while self.sign("-").is_some() { minus = !minus }
        let mut a = self.value()?;
        if self.sign("^").is_some() {
            self.deeper()?;
            a = Tree::Two('^', a.into(), self.signed()?.into());
            self.deep -= 1;
        }
        Ok(if minus { Tree::Minus(a.into()) } else { a })
    }
    fn value(&mut self) -> Read {
        let Some((r, w)) = self.words.get(self.at).cloned() else { return self.wrong() };
        match w {
            Word::Number(x) => { self.at += 1; Ok(Tree::Number(x, self.text[r].to_owned())) }
            Word::Sign('(') => {
                self.at += 1;
                let a = self.all()?;
                if self.sign(")").is_none() { return self.wrong() }
                Ok(a)
            }
            Word::Sign(_) => self.wrong(),
            Word::Name(n) => {
                self.at += 1;
                if self.sign("(").is_none() { return Ok(Tree::Name(n)) }
                let mut a = vec![];
                if self.sign(")").is_none() {
                    loop {
                        a.push(self.all()?);
                        if self.sign(",").is_some() { continue }
                        if self.sign(")").is_some() { break }
                        return self.wrong();
                    }
                }
                Ok(Tree::Call(n, a))
            }
        }
    }
}

impl Tree {
    /// How tightly it holds together, to know where brackets are needed.
    fn bond(&self) -> u8 {
        match self { Self::Two('<' | '>', ..) => 1, Self::Two('+' | '-', ..) => 2, Self::Two('*' | '/', ..) => 3, Self::Minus(_) => 4, Self::Two(..) => 5, _ => 6 }
    }
    fn write(&self, out: &mut String, least: u8) {
        let brackets = self.bond() < least;
        if brackets { out.push('(') }
        match self {
            Self::Number(_, t) | Self::Name(t) => out.push_str(t),
            Self::Call(n, a) => {
                out.push_str(n);
                out.push('(');
                for (i, a) in a.iter().enumerate() { if i > 0 { out.push_str(", ") } a.write(out, 0) }
                out.push(')');
            }
            Self::Minus(a) => { out.push('-'); a.write(out, 5) }
            Self::Two('^', a, b) => { a.write(out, 6); out.push_str(" ^ "); b.write(out, 4) }
            Self::Two(c, a, b) => { let n = self.bond(); a.write(out, n); let _ = write!(out, " {c} "); b.write(out, n + 1) }
        }
        if brackets { out.push(')') }
    }
    /// The same without a name. Nothing when nothing sensible remains.
    fn without(self, gone: &dyn Fn(&str) -> bool) -> Option<Self> {
        Some(match self {
            Self::Name(n) if gone(&n) => return None,
            Self::Number(..) | Self::Name(_) => self,
            Self::Minus(a) => Self::Minus(a.without(gone)?.into()),
            Self::Two(c, a, b) => match (c, a.without(gone), b.without(gone)) {
                (_, Some(a), Some(b)) => Self::Two(c, a.into(), b.into()),
                ('<' | '>', ..) | (_, None, None) | ('/' | '^', None, _) => return None,
                (_, Some(a), None) => a,
                ('-', None, Some(b)) => Self::Minus(b.into()),
                (_, None, Some(b)) => b,
            },
            Self::Call(n, a) => {
                let all = a.len();
                let mut left: Vec<Self> = a.into_iter().filter_map(|a| a.without(gone)).collect();
                if left.len() == all { return Some(Self::Call(n, left)) }
                if left.is_empty() || all == 1 { return None }
                left.swap_remove(0)
            }
        })
    }
}

impl Formula {
    /// Text that is only a number becomes one.
    pub fn read(t: &str) -> Self {
        match t.trim().parse::<f32>() { Ok(x) if x.is_finite() => Self::Number(x), _ => Self::Text(t.trim().to_owned()) }
    }
    pub(crate) fn tree(&self) -> Read {
        match self {
            Self::Number(x) if x.is_finite() => Ok(Tree::Number(*x, x.to_string())),
            Self::Number(_) => Err("the number is not finite".into()),
            Self::Text(t) => {
                let words = split(t)?;
                let mut r = Reader { words: &words, at: 0, text: t, deep: 0 };
                let x = r.all()?;
                if r.at < words.len() { return r.wrong() }
                Ok(x)
            }
        }
    }
    pub(crate) fn from_tree(t: &Tree) -> Self {
        let mut s = String::new();
        t.write(&mut s, 0);
        Self::read(&s)
    }
    fn spots(&self) -> Vec<(Range<usize>, String)> {
        let Self::Text(t) = self else { return vec![] };
        let words = split(t).unwrap_or_default();
        words.iter().enumerate().filter_map(|(i, (r, w))| match w {
            Word::Name(n) if n != "pi" && !matches!(words.get(i + 1), Some((_, Word::Sign('(')))) => Some((r.clone(), n.clone())),
            _ => None,
        }).collect()
    }
    /// What it takes from elsewhere, each once.
    pub fn names(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for (_, n) in self.spots() { if !out.contains(&n) { out.push(n) } }
        out
    }
    pub fn number(&self) -> Option<f32> {
        match self { Self::Number(x) => Some(*x), Self::Text(_) => None }
    }
    /// As one would write it.
    pub fn text(&self) -> String {
        match self { Self::Number(x) => format!("{x}"), Self::Text(t) => t.clone() }
    }
    /// Calls a part by another name.
    pub fn rename(&mut self, old: &str, new: &str) {
        let spots = self.spots();
        let Self::Text(t) = self else { return };
        for (r, n) in spots.into_iter().rev() {
            if n == old { t.replace_range(r, new) }
            else if let Some(side) = n.strip_prefix(old).filter(|s| s.starts_with('.')) { t.replace_range(r, &format!("{new}{side}")) }
        }
    }
    /// Takes a name out. What remains keeps its sense; when nothing does, it becomes `empty`.
    pub fn cut(&mut self, gone: &dyn Fn(&str) -> bool, empty: f32) {
        if !self.spots().iter().any(|s| gone(&s.1)) { return }
        *self = self.tree().ok().and_then(|t| t.without(gone)).map_or(Self::Number(empty), |t| Self::from_tree(&t));
    }
    /// Adds or multiplies with something more.
    pub fn with(&self, sign: char, name: &str) -> Self {
        let more = Tree::Name(name.to_owned());
        self.tree().map_or(Self::from(name), |t| Self::from_tree(&Tree::Two(sign, t.into(), more.into())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas_can_be_changed() {
        let cut = |t: &str, n: &str| { let mut f = Formula::from(t); f.cut(&|x| x == n || x.strip_prefix(n).is_some_and(|r| r.starts_with('.')), 7.0); f.text() };
        assert_eq!(cut("tone * env * velocity", "env"), "tone * velocity");
        assert_eq!(cut("a + b * (c - 0.50)", "b"), "a + (c - 0.50)");
        assert_eq!(cut("a - b", "a"), "-b");
        assert_eq!(cut("a / b", "a"), "7");
        assert_eq!(cut("mix(a, b.left, 0.5)", "b"), "a");
        assert_eq!(cut("tanh(a) * 2", "a"), "2");
        assert_eq!(cut("a", "x"), "a");
        for t in ["2 ^ -x", "(2 ^ x) ^ y", "-(a + b)", "a - (b - c)", "a / (b * c)", "a < b", "clamp(x, -1, 1e3)", "(-a) ^ 2", "a.left * .5"] {
            let f = Formula::from(t);
            let again = Formula::from_tree(&f.tree().unwrap());
            assert_eq!(again.tree().unwrap(), f.tree().unwrap(), "{t} became {}", again.text());
        }
        let mut f = Formula::from("tone + tones * sin(tone.left)");
        f.rename("tone", "lead");
        assert_eq!(f.text(), "lead + tones * sin(lead.left)");
        assert_eq!(f.names(), ["lead", "tones", "lead.left"]);
        assert_eq!(Formula::from("a + b").with('*', "env").text(), "(a + b) * env");
        assert!(Formula::from("a + é").tree().unwrap_err().contains("é"));
    }
}
