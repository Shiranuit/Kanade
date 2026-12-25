//! Instruments and effects put together from small parts, with formulas between them.

use serde::{Deserialize, Serialize};

use crate::{Envelope, Result, Wave, fail};

/// A sound of one's own. Each part has a name, and formulas use what it gives: `tone * env * velocity`.
///
/// Formulas know, for instruments, `hz`, `pitch`, `velocity` (0 to 1) and `gate` (1 while the key is held);
/// for effects `left`, `right` and `input` (both together); for all `beat`, `bpm`, `time` (seconds) and the names of knobs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Patch {
    pub name: String,
    /// Notes that sound at once.
    pub voices: u8,
    pub knobs: Vec<Knob>,
    pub parts: Vec<Part>,
    /// What is heard, or only on the left when `right` is given too.
    pub out: Formula,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<Formula>,
}

impl Default for Patch {
    fn default() -> Self {
        Self { name: "Patch".into(), voices: 12, knobs: vec![], parts: vec![], out: Formula::Number(0.0), right: None }
    }
}

/// A value to change while it sounds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Knob {
    pub name: String,
    pub value: f32,
    #[serde(default)]
    pub low: f32,
    #[serde(default = "one")]
    pub high: f32,
}

fn one() -> f32 { 1.0 }
fn second() -> f32 { 1.0 }
fn bright() -> Formula { Formula::Number(0.0) }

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub name: String,
    #[serde(flatten)]
    pub kind: PartKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pass {
    #[default]
    Low,
    High,
    Band,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "part", rename_all = "snake_case")]
pub enum PartKind {
    /// -1 to 1, `hz` times a second. `turn` moves its place, in whole turns.
    Wave { shape: Wave, hz: Formula, #[serde(default)] turn: Formula },
    Noise,
    /// A new random value from -1 to 1, `hz` times a second.
    Random { hz: Formula },
    /// 0 to 1, begins with each note. Times in seconds.
    Envelope(Envelope),
    /// `resonance` from 0 to 1.
    Filter { #[serde(default)] shape: Pass, input: Formula, hz: Formula, #[serde(default)] resonance: Formula },
    /// `feedback` brings back what comes out, `damping` (0 to 1) makes that darker each time. `longest` is the most `seconds` can be.
    /// With `seconds` of `1 / hz` and much feedback it is a string.
    Delay { input: Formula, seconds: Formula, #[serde(default)] feedback: Formula, #[serde(default = "bright")] damping: Formula, #[serde(default = "second")] longest: f32 },
    /// Follows `input` with a delay of about `seconds`.
    Slow { input: Formula, seconds: Formula },
    /// How loud `input` is. Times in seconds.
    Level { input: Formula, attack: f32, release: f32 },
    /// A name for a calculation.
    Value { value: Formula },
}

/// What formulas know without being told, by place in the registers.
pub const KNOWN: [&str; 10] = ["hz", "pitch", "velocity", "gate", "left", "right", "input", "beat", "bpm", "time"];
/// Knobs come after them.
pub const KNOBS: usize = KNOWN.len();
pub const MOST_KNOBS: usize = 24;
const MOST_PARTS: usize = 64;
const MOST_STEPS: usize = 600;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum One {
    Minus, Sin, Cos, Tanh, Abs, Sqrt, Floor, Fract,
    /// dB to a factor.
    Db,
    /// Two to the power of it.
    Up,
    /// MIDI key to Hz.
    Note,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Two { Add, Sub, Mul, Div, Pow, Min, Max, Less, More }

/// One step of the finished calculation. Numbers are places in the registers.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    One(One, usize, usize),
    Two(Two, usize, usize, usize),
    /// Part number, what goes in, where it goes.
    Part(usize, [usize; 4], usize),
}

/// A patch, ready to be calculated from top to bottom.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Program {
    pub steps: Vec<Step>,
    pub registers: usize,
    /// Registers that never change.
    pub fixed: Vec<(usize, f32)>,
    pub out: [usize; 2],
}

struct Maker<'a> {
    patch: &'a Patch,
    program: Program,
    /// 0 not looked at yet, 1 being worked on, 2 done.
    state: Vec<(u8, usize)>,
    effect: bool,
}

impl Patch {
    /// Checks everything and puts the calculation in order.
    pub fn program(&self, effect: bool) -> Result<Program> {
        if self.parts.len() > MOST_PARTS { return fail(format!("A patch can have {MOST_PARTS} parts at most")) }
        if self.knobs.len() > MOST_KNOBS { return fail(format!("A patch can have {MOST_KNOBS} knobs at most")) }
        let mut names: Vec<&str> = KNOWN.to_vec();
        for n in self.knobs.iter().map(|k| k.name.as_str()).chain(self.parts.iter().map(|p| p.name.as_str())) {
            let good = n.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !good { return fail(format!("\"{n}\" cannot be used as a name: use letters, digits and _")) }
            if names.contains(&n) { return fail(format!("The name \"{n}\" is used twice, or has a meaning of its own")) }
            names.push(n);
        }
        if self.knobs.iter().any(|k| ![k.value, k.low, k.high].iter().all(|x| x.is_finite()) || k.high <= k.low) { return fail("Each knob needs a `high` above its `low`") }
        let mut m = Maker { patch: self, program: Program { registers: KNOBS + MOST_KNOBS, ..Default::default() }, state: vec![(0, 0); self.parts.len()], effect };
        let left = m.formula(&self.out, "out")?;
        let right = self.right.as_ref().map(|r| m.formula(r, "right")).transpose()?.unwrap_or(left);
        // Parts that nothing uses are still looked at, so that mistakes in them show.
        for i in 0..self.parts.len() { m.part(i)?; }
        let mut p = m.program;
        if p.steps.len() > MOST_STEPS { return fail("The patch is too large") }
        p.out = [left, right];
        Ok(p)
    }
    /// Sets knobs by their names.
    pub fn turn(&mut self, name: &str, value: f32) -> Result<()> {
        let all = self.knobs.iter().map(|k| k.name.as_str()).collect::<Vec<_>>().join(", ");
        let Some(k) = self.knobs.iter_mut().find(|k| k.name.eq_ignore_ascii_case(name)) else { return fail(format!("{} has no knob \"{name}\". It has: {all}", self.name)) };
        if !(k.low..=k.high).contains(&value) { return fail(format!("{} goes from {} to {}", k.name, k.low, k.high)) }
        k.value = value;
        Ok(())
    }
    pub fn has_envelope(&self) -> bool {
        self.parts.iter().any(|p| matches!(p.kind, PartKind::Envelope(_)))
    }
    /// The same but for where its knobs stand, so a running one need not begin anew.
    pub fn same_build(&self, other: &Self) -> bool {
        self.voices == other.voices && self.parts == other.parts && self.out == other.out && self.right == other.right && self.knobs.len() == other.knobs.len() && self.knobs.iter().zip(&other.knobs).all(|(a, b)| a.name == b.name)
    }
}

impl Maker<'_> {
    fn new_register(&mut self) -> usize {
        self.program.registers += 1;
        self.program.registers - 1
    }
    fn fixed(&mut self, x: f32) -> usize {
        if let Some(f) = self.program.fixed.iter().find(|f| f.1.to_bits() == x.to_bits()) { return f.0 }
        let r = self.new_register();
        self.program.fixed.push((r, x));
        r
    }

    fn part(&mut self, i: usize) -> Result<usize> {
        let p = &self.patch.parts[i];
        match self.state[i] {
            (2, r) => return Ok(r),
            (1, _) => return fail(format!("\"{}\" depends on itself. Only the `feedback` of a delay can bring sound back", p.name)),
            _ => self.state[i].0 = 1,
        }
        let n = &p.name;
        let effect = self.effect;
        let mut f = |x: &Formula, what: &str| self.formula(x, &format!("{n}, {what}"));
        let input = match &p.kind {
            PartKind::Wave { hz, turn, .. } => [f(hz, "hz")?, f(turn, "turn")?, 0, 0],
            PartKind::Noise => [0; 4],
            PartKind::Random { hz } => [f(hz, "hz")?, 0, 0, 0],
            PartKind::Envelope(e) => {
                if effect { return fail(format!("\"{n}\": envelopes belong to instruments. In an effect, `level` follows how loud the sound is")) }
                if ![e.attack, e.decay, e.sustain, e.release].iter().all(|x| x.is_finite() && *x >= 0.0) { return fail(format!("\"{n}\" needs times of 0 or more")) }
                [0; 4]
            }
            PartKind::Filter { input, hz, resonance, .. } => [f(input, "input")?, f(hz, "hz")?, f(resonance, "resonance")?, 0],
            PartKind::Delay { input, seconds, feedback, damping, longest } => {
                let most = if effect { 10.0 } else { 2.0 };
                if !(0.001..=most).contains(longest) { return fail(format!("\"{n}\": `longest` can be up to {most} seconds")) }
                [f(input, "input")?, f(seconds, "seconds")?, f(feedback, "feedback")?, f(damping, "damping")?]
            }
            PartKind::Slow { input, seconds } => [f(input, "input")?, f(seconds, "seconds")?, 0, 0],
            PartKind::Level { input, attack, release } => {
                if ![attack, release].iter().all(|x| x.is_finite() && **x >= 0.0) { return fail(format!("\"{n}\" needs times of 0 or more")) }
                [f(input, "input")?, 0, 0, 0]
            }
            PartKind::Value { value } => {
                let r = f(value, "value")?;
                self.state[i] = (2, r);
                return Ok(r);
            }
        };
        let r = self.new_register();
        self.program.steps.push(Step::Part(i, input, r));
        self.state[i] = (2, r);
        Ok(r)
    }

    fn formula(&mut self, f: &Formula, place: &str) -> Result<usize> {
        match f {
            Formula::Number(x) if x.is_finite() => Ok(self.fixed(*x)),
            Formula::Number(_) => fail(format!("In {place}: the number is not finite")),
            Formula::Text(t) => {
                let words = split(t).map_err(|e| crate::Error(format!("In {place}: {e}")))?;
                let mut r = Reader { words: &words, at: 0, place, text: t, deep: 0 };
                let x = r.sum(self)?;
                if r.at < words.len() { return r.wrong() }
                Ok(x)
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Word {
    Number(f32),
    Name(String),
    Sign(char),
}

fn split(t: &str) -> std::result::Result<Vec<Word>, String> {
    let c: Vec<char> = t.chars().collect();
    let (mut i, mut out) = (0, vec![]);
    while i < c.len() {
        let from = i;
        match c[i] {
            x if x.is_whitespace() => i += 1,
            x if x.is_ascii_digit() || x == '.' => {
                while i < c.len() && (c[i].is_ascii_digit() || c[i] == '.' || (matches!(c[i], 'e' | 'E') && c.get(i + 1).is_some_and(|n| n.is_ascii_digit() || *n == '-'))) {
                    i += if matches!(c[i], 'e' | 'E') { 2 } else { 1 };
                }
                let s: String = c[from..i.min(c.len())].iter().collect();
                out.push(Word::Number(s.parse::<f32>().ok().filter(|x| x.is_finite()).ok_or(format!("\"{s}\" is no number"))?));
            }
            x if x.is_ascii_alphabetic() || x == '_' => {
                while i < c.len() && (c[i].is_ascii_alphanumeric() || c[i] == '_') { i += 1 }
                out.push(Word::Name(c[from..i].iter().collect()));
            }
            x if "+-*/^(),<>".contains(x) => { out.push(Word::Sign(x)); i += 1 }
            x => return Err(format!("\"{x}\" has no meaning in \"{t}\"")),
        }
    }
    Ok(out)
}

struct Reader<'a> {
    words: &'a [Word],
    at: usize,
    place: &'a str,
    text: &'a str,
    deep: usize,
}

impl Reader<'_> {
    fn wrong<T>(&self) -> Result<T> {
        let near = match self.words.get(self.at) { Some(Word::Name(n)) => format!("\"{n}\""), Some(Word::Sign(c)) => format!("\"{c}\""), Some(Word::Number(x)) => format!("\"{x}\""), None => "the end".into() };
        fail(format!("In {}: \"{}\" makes no sense at {near}", self.place, self.text))
    }
    fn sign(&mut self, all: &str) -> Option<char> {
        match self.words.get(self.at) { Some(Word::Sign(c)) if all.contains(*c) => { self.at += 1; Some(*c) } _ => None }
    }
    fn two(m: &mut Maker, t: Two, a: usize, b: usize) -> usize {
        let r = m.new_register();
        m.program.steps.push(Step::Two(t, a, b, r));
        r
    }

    fn sum(&mut self, m: &mut Maker) -> Result<usize> {
        self.deep += 1;
        if self.deep > 60 { return fail(format!("In {}: too many brackets", self.place)) }
        let mut a = self.added(m)?;
        while let Some(c) = self.sign("<>") {
            let b = self.added(m)?;
            a = Self::two(m, if c == '<' { Two::Less } else { Two::More }, a, b);
        }
        self.deep -= 1;
        Ok(a)
    }
    fn added(&mut self, m: &mut Maker) -> Result<usize> {
        let mut a = self.product(m)?;
        while let Some(c) = self.sign("+-") {
            let b = self.product(m)?;
            a = Self::two(m, if c == '+' { Two::Add } else { Two::Sub }, a, b);
        }
        Ok(a)
    }
    fn product(&mut self, m: &mut Maker) -> Result<usize> {
        let mut a = self.signed(m)?;
        while let Some(c) = self.sign("*/") {
            let b = self.signed(m)?;
            a = Self::two(m, if c == '*' { Two::Mul } else { Two::Div }, a, b);
        }
        Ok(a)
    }
    fn signed(&mut self, m: &mut Maker) -> Result<usize> {
        let mut minus = false;
        while self.sign("-").is_some() { minus = !minus }
        let a = self.value(m)?;
        let a = if self.sign("^").is_some() {
            self.deep += 1;
            if self.deep > 60 { return self.wrong() }
            let b = self.signed(m)?;
            self.deep -= 1;
            Self::two(m, Two::Pow, a, b)
        } else { a };
        if !minus { return Ok(a) }
        let r = m.new_register();
        m.program.steps.push(Step::One(One::Minus, a, r));
        Ok(r)
    }
    fn value(&mut self, m: &mut Maker) -> Result<usize> {
        let Some(w) = self.words.get(self.at).cloned() else { return self.wrong() };
        match w {
            Word::Number(x) => { self.at += 1; Ok(m.fixed(x)) }
            Word::Sign('(') => {
                self.at += 1;
                let a = self.sum(m)?;
                if self.sign(")").is_none() { return self.wrong() }
                Ok(a)
            }
            Word::Sign(_) => self.wrong(),
            Word::Name(n) => {
                self.at += 1;
                if self.sign("(").is_some() { return self.call(m, &n) }
                if n == "pi" { return Ok(m.fixed(std::f32::consts::PI)) }
                if let Some(i) = KNOWN.iter().position(|k| *k == n) {
                    if m.effect == (i < 4) && i < 7 { return fail(format!("In {}: `{n}` is only known in {}", self.place, if m.effect { "instruments" } else { "effects" })) }
                    return Ok(i);
                }
                if let Some(i) = m.patch.knobs.iter().position(|k| k.name == n) { return Ok(KNOBS + i) }
                if let Some(i) = m.patch.parts.iter().position(|k| k.name == n) { return m.part(i) }
                fail(format!("In {}: there is nothing named \"{n}\"", self.place))
            }
        }
    }
    fn call(&mut self, m: &mut Maker, n: &str) -> Result<usize> {
        let mut a = vec![];
        if self.sign(")").is_none() {
            loop {
                a.push(self.sum(m)?);
                if self.sign(",").is_some() { continue }
                if self.sign(")").is_some() { break }
                return self.wrong();
            }
        }
        let one = match n {
            "sin" => Some(One::Sin), "cos" => Some(One::Cos), "tanh" => Some(One::Tanh), "abs" => Some(One::Abs), "sqrt" => Some(One::Sqrt),
            "floor" => Some(One::Floor), "fract" => Some(One::Fract), "db" => Some(One::Db), "up" => Some(One::Up), "note" => Some(One::Note), _ => None,
        };
        match (n, one, &a[..]) {
            (_, Some(o), [x]) => {
                let r = m.new_register();
                m.program.steps.push(Step::One(o, *x, r));
                Ok(r)
            }
            ("min", _, [x, y]) => Ok(Self::two(m, Two::Min, *x, *y)),
            ("max", _, [x, y]) => Ok(Self::two(m, Two::Max, *x, *y)),
            ("clamp", _, [x, low, high]) => { let r = Self::two(m, Two::Max, *x, *low); Ok(Self::two(m, Two::Min, r, *high)) }
            ("mix", _, [x, y, t]) => { let d = Self::two(m, Two::Sub, *y, *x); let d = Self::two(m, Two::Mul, d, *t); Ok(Self::two(m, Two::Add, *x, d)) }
            (_, Some(_), _) => fail(format!("In {}: {n} takes one value", self.place)),
            ("min" | "max", ..) => fail(format!("In {}: {n} takes two values", self.place)),
            ("clamp" | "mix", ..) => fail(format!("In {}: {n} takes three values", self.place)),
            _ => fail(format!("In {}: there is no function \"{n}\". There are sin, cos, tanh, abs, sqrt, floor, fract, db, up, note, min, max, clamp and mix", self.place)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch(x: serde_json::Value) -> Patch {
        serde_json::from_value(x).unwrap()
    }

    #[test]
    fn mistakes_are_named() {
        let no = |x: serde_json::Value, effect: bool| patch(x).program(effect).unwrap_err().0;
        let p = serde_json::json!({ "parts": [{ "name": "env", "part": "envelope", "attack": 0.1, "decay": 1, "sustain": 0, "release": 0.3 }, { "name": "tone", "part": "wave", "shape": "sine", "hz": "hz * 2" }], "out": "tone * env ^ 2 * velocity" });
        assert_eq!(patch(p).program(false).unwrap().steps.len(), 6);
        assert!(no(serde_json::json!({ "out": "tone" }), false).contains("nothing named \"tone\""));
        assert!(no(serde_json::json!({ "out": "2 +" }), false).contains("at the end"));
        assert!(no(serde_json::json!({ "out": "sin(1, 2)" }), false).contains("one value"));
        assert!(no(serde_json::json!({ "out": "left" }), false).contains("only known in effects"));
        assert!(no(serde_json::json!({ "out": "hz" }), true).contains("only known in instruments"));
        assert!(no(serde_json::json!({ "parts": [{ "name": "a", "part": "value", "value": "b" }, { "name": "b", "part": "value", "value": "a" }], "out": "a" }), true).contains("depends on itself"));
        assert!(no(serde_json::json!({ "out": "(".repeat(5000) }), true).contains("too many"));
        assert!(no(serde_json::json!({ "out": format!("{}1", "2^".repeat(5000)) }), true).contains("makes no sense"));
    }
}
