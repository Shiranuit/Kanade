//! Notes, scales and chords.

use serde::{Deserialize, Serialize};

use crate::{Note, Result, fail};

const SHARPS: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
const FLATS: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "Gb", "G", "Ab", "A", "Bb", "B"];

/// "C4" is 60.
pub fn note_name(pitch: u8, flats: bool) -> String {
    format!("{}{}", pitch_class_name(pitch % 12, flats), pitch as i32 / 12 - 1)
}

pub fn pitch_class_name(pc: u8, flats: bool) -> &'static str {
    (if flats { FLATS } else { SHARPS })[pc as usize % 12]
}

/// Reads the letter and accidentals at the start of `text`.
fn parse_class(text: &str) -> Option<(u8, &str)> {
    let mut chars = text.chars();
    let base: i32 = match chars.next()?.to_ascii_uppercase() {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let (mut pc, mut rest) = (base, chars.as_str());
    while let Some(c) = rest.chars().next() {
        match c {
            '#' | '♯' => pc += 1,
            'b' | '♭' => pc -= 1,
            _ => break,
        }
        rest = &rest[c.len_utf8()..];
    }
    Some((pc.rem_euclid(12) as u8, rest))
}

/// "F#4", "Bb3" or a MIDI number.
pub fn parse_note(text: &str) -> Result<u8> {
    let text = text.trim();
    if let Ok(n) = text.parse::<u8>() {
        return if n < 128 { Ok(n) } else { fail(format!("{n} is above the highest MIDI note, 127")) };
    }
    if let Some((_, rest)) = parse_class(text)
        && let Ok(octave) = rest.parse::<i32>() {
            // B#3 is C4 and Cb4 is B3, so count from the letter.
            let letter = parse_class(&text[..1]).map_or(0, |x| x.0) as i32;
            let shift: i32 = text[1..text.len() - rest.len()].chars().map(|c| if c == '#' || c == '♯' { 1 } else { -1 }).sum();
            let n = (octave + 1) * 12 + letter + shift;
            if (0..128).contains(&n) {
                return Ok(n as u8);
            }
        }
    fail(format!("\"{text}\" is not a note. Write for example C4, F#3 or Bb5"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scale {
    Major,
    Minor,
    HarmonicMinor,
    MelodicMinor,
    Dorian,
    Phrygian,
    Lydian,
    Mixolydian,
    Locrian,
    MajorPentatonic,
    MinorPentatonic,
    Blues,
    /// Miyako-bushi, the dark Japanese scale.
    In,
    /// The bright Japanese folk scale.
    Yo,
    Hirajoshi,
    Insen,
    WholeTone,
    PhrygianDominant,
}

impl Scale {
    pub const ALL: [Scale; 18] = [
        Scale::Major,
        Scale::Minor,
        Scale::HarmonicMinor,
        Scale::MelodicMinor,
        Scale::Dorian,
        Scale::Phrygian,
        Scale::Lydian,
        Scale::Mixolydian,
        Scale::Locrian,
        Scale::MajorPentatonic,
        Scale::MinorPentatonic,
        Scale::Blues,
        Scale::In,
        Scale::Yo,
        Scale::Hirajoshi,
        Scale::Insen,
        Scale::WholeTone,
        Scale::PhrygianDominant,
    ];
    pub fn steps(self) -> &'static [u8] {
        match self {
            Self::Major => &[0, 2, 4, 5, 7, 9, 11],
            Self::Minor => &[0, 2, 3, 5, 7, 8, 10],
            Self::HarmonicMinor => &[0, 2, 3, 5, 7, 8, 11],
            Self::MelodicMinor => &[0, 2, 3, 5, 7, 9, 11],
            Self::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            Self::Phrygian => &[0, 1, 3, 5, 7, 8, 10],
            Self::Lydian => &[0, 2, 4, 6, 7, 9, 11],
            Self::Mixolydian => &[0, 2, 4, 5, 7, 9, 10],
            Self::Locrian => &[0, 1, 3, 5, 6, 8, 10],
            Self::MajorPentatonic => &[0, 2, 4, 7, 9],
            Self::MinorPentatonic => &[0, 3, 5, 7, 10],
            Self::Blues => &[0, 3, 5, 6, 7, 10],
            Self::In => &[0, 1, 5, 7, 8],
            Self::Yo => &[0, 2, 5, 7, 9],
            Self::Hirajoshi => &[0, 2, 3, 7, 8],
            Self::Insen => &[0, 1, 5, 7, 10],
            Self::WholeTone => &[0, 2, 4, 6, 8, 10],
            Self::PhrygianDominant => &[0, 1, 4, 5, 7, 8, 10],
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Major => "major",
            Self::Minor => "minor",
            Self::HarmonicMinor => "harmonic minor",
            Self::MelodicMinor => "melodic minor",
            Self::Dorian => "dorian",
            Self::Phrygian => "phrygian",
            Self::Lydian => "lydian",
            Self::Mixolydian => "mixolydian",
            Self::Locrian => "locrian",
            Self::MajorPentatonic => "major pentatonic",
            Self::MinorPentatonic => "minor pentatonic",
            Self::Blues => "blues",
            Self::In => "in (miyako-bushi)",
            Self::Yo => "yo",
            Self::Hirajoshi => "hirajoshi",
            Self::Insen => "insen",
            Self::WholeTone => "whole tone",
            Self::PhrygianDominant => "phrygian dominant",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Key {
    /// 0 is C.
    pub root: u8,
    pub scale: Scale,
}

impl Key {
    pub fn contains(self, pitch: u8) -> bool {
        self.scale.steps().contains(&((pitch + 12 - self.root % 12) % 12))
    }
    /// The root of the major key with the same notes, or for short scales with the closest ones.
    pub fn major(self) -> u8 {
        let up = match self.scale {
            Scale::Major | Scale::MajorPentatonic | Scale::WholeTone => 0,
            Scale::Lydian => 7,
            Scale::Mixolydian | Scale::Yo => 5,
            Scale::Dorian => 10,
            Scale::Minor | Scale::HarmonicMinor | Scale::MelodicMinor | Scale::MinorPentatonic | Scale::Blues | Scale::Hirajoshi => 3,
            Scale::Phrygian | Scale::PhrygianDominant | Scale::In | Scale::Insen => 8,
            Scale::Locrian => 1,
        };
        (self.root + up) % 12
    }
    /// Is this key usually written with flats?
    pub fn flats(self) -> bool {
        matches!(self.major(), 5 | 10 | 3 | 8 | 1)
    }
    pub fn name(self) -> String {
        format!("{} {}", pitch_class_name(self.root, self.flats()), self.scale.name())
    }
    /// "D minor", "F# dorian", "Bb" (major), "Am".
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        let Some((root, rest)) = parse_class(text) else { return fail(format!("\"{text}\" is not a key. Write for example \"D minor\"")) };
        let word: String = rest.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect();
        let scale = match word.as_str() {
            "" | "maj" => Some(Scale::Major),
            "m" | "min" | "naturalminor" | "aeolian" => Some(Scale::Minor),
            "ionian" => Some(Scale::Major),
            "miyakobushi" | "in" => Some(Scale::In),
            "pentatonic" => Some(Scale::MajorPentatonic),
            w => Scale::ALL.into_iter().find(|s| s.name().chars().filter(|c| c.is_alphabetic()).collect::<String>() == w),
        };
        match scale {
            Some(scale) => Ok(Self { root, scale }),
            None => fail(format!("Unknown scale in \"{text}\". Known: {}", Scale::ALL.map(Scale::name).join(", "))),
        }
    }
}

const QUALITIES: [(&str, &[u8]); 24] = [
    ("", &[0, 4, 7]),
    ("m", &[0, 3, 7]),
    ("5", &[0, 7]),
    ("sus4", &[0, 5, 7]),
    ("sus2", &[0, 2, 7]),
    ("dim", &[0, 3, 6]),
    ("aug", &[0, 4, 8]),
    ("7", &[0, 4, 7, 10]),
    ("m7", &[0, 3, 7, 10]),
    ("maj7", &[0, 4, 7, 11]),
    ("mmaj7", &[0, 3, 7, 11]),
    ("m7b5", &[0, 3, 6, 10]),
    ("dim7", &[0, 3, 6, 9]),
    ("6", &[0, 4, 7, 9]),
    ("m6", &[0, 3, 7, 9]),
    ("add9", &[0, 4, 7, 2]),
    ("madd9", &[0, 3, 7, 2]),
    ("9", &[0, 4, 7, 10, 2]),
    ("m9", &[0, 3, 7, 10, 2]),
    ("maj9", &[0, 4, 7, 11, 2]),
    ("7sus4", &[0, 5, 7, 10]),
    ("11", &[0, 4, 7, 10, 2, 5]),
    ("m11", &[0, 3, 7, 10, 2, 5]),
    ("13", &[0, 4, 7, 10, 2, 9]),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Chord {
    pub root: u8,
    quality: u8,
    pub bass: Option<u8>,
}

impl Chord {
    /// "Dm", "Bb", "F#m7", "C/E", "Gsus4".
    pub fn parse(text: &str) -> Result<Self> {
        let bad = || crate::Error(format!("\"{text}\" is not a chord I know. Write for example Dm, Bbmaj7, Gsus4 or C/E"));
        let (body, bass) = match text.trim().split_once('/') {
            Some((a, b)) => (a, Some(parse_class(b).filter(|x| x.1.is_empty()).ok_or_else(bad)?.0)),
            None => (text.trim(), None),
        };
        let (root, rest) = parse_class(body).ok_or_else(bad)?;
        let word = match rest {
            "maj" | "M" => "",
            "min" | "-" => "m",
            "M7" | "Maj7" | "Δ" => "maj7",
            "min7" | "-7" => "m7",
            "sus" => "sus4",
            "°" | "o" => "dim",
            "+" => "aug",
            "ø" | "ø7" => "m7b5",
            "°7" => "dim7",
            w => w,
        };
        let quality = QUALITIES.iter().position(|q| q.0 == word).ok_or_else(bad)? as u8;
        Ok(Self { root, quality, bass })
    }
    /// The same chord `by` semitones higher.
    pub fn moved(self, by: u8) -> Self {
        Self { root: (self.root + by) % 12, bass: self.bass.map(|b| (b + by) % 12), ..self }
    }
    /// Pitch classes, root first.
    pub fn classes(self) -> Vec<u8> {
        QUALITIES[self.quality as usize].1.iter().map(|s| (self.root + s) % 12).collect()
    }
    pub fn name(self, flats: bool) -> String {
        let mut s = format!("{}{}", pitch_class_name(self.root, flats), QUALITIES[self.quality as usize].0);
        if let Some(b) = self.bass.filter(|b| *b != self.root) {
            s += "/";
            s += pitch_class_name(b, flats);
        }
        s
    }
    /// The chord's place in a key, such as "VI" or "iv".
    pub fn numeral(self, key: Key) -> Option<String> {
        let steps: &[u8] = if key.scale.steps().len() == 7 {
            key.scale.steps()
        } else if key.scale.steps().contains(&4) {
            Scale::Major.steps()
        } else {
            Scale::Minor.steps()
        };
        let degree = steps.iter().position(|s| (key.root + s) % 12 == self.root)?;
        let roman = ["I", "II", "III", "IV", "V", "VI", "VII"][degree];
        let intervals = QUALITIES[self.quality as usize].1;
        let quality = QUALITIES[self.quality as usize].0;
        Some(if intervals.contains(&3) { format!("{}{}", roman.to_lowercase(), quality.trim_start_matches('m')) } else { format!("{roman}{quality}") })
    }
    /// `count` notes of the chord from `low` upward.
    pub fn voicing(self, low: u8, count: usize) -> Vec<u8> {
        let classes = self.classes();
        (low..128).filter(|p| classes.contains(&(p % 12))).take(count).collect()
    }

    /// The best name for a set of sounding pitch classes, weighted by how long each lasts.
    pub fn detect(weights: &[f64; 12], bass: Option<u8>) -> Option<(Self, f64)> {
        let total: f64 = weights.iter().sum();
        if total <= 0.0 {
            return None;
        }
        let mut best: Option<(Self, f64)> = None;
        for (quality, (_, steps)) in QUALITIES.iter().enumerate() {
            for root in 0..12u8 {
                let inside: f64 = steps.iter().map(|s| weights[((root + s) % 12) as usize]).sum();
                let missing = steps.iter().filter(|s| weights[((root + **s) % 12) as usize] < total * 0.03).count() as f64;
                // Prefer simple chords, sounding roots and a root in the bass.
                let score = inside / total - 0.22 * missing - 0.035 * steps.len() as f64 - 0.002 * quality as f64
                    + if bass == Some(root) { 0.12 } else { 0.0 }
                    + 0.05 * weights[root as usize] / total;
                if best.is_none_or(|b| score > b.1) {
                    best = Some((Self { root, quality: quality as u8, bass }, score));
                }
            }
        }
        best
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChordSpan {
    pub start: f64,
    pub end: f64,
    pub chord: Option<Chord>,
}

/// Names the harmony in steps of `grid` beats; equal neighbours are joined.
pub fn chords(notes: &[Note], length: f64, grid: f64) -> Vec<ChordSpan> {
    let mut out: Vec<ChordSpan> = vec![];
    for i in 0..(length / grid).ceil().max(0.0) as usize {
        let (a, b) = (i as f64 * grid, ((i + 1) as f64 * grid).min(length));
        let (mut weights, mut bass) = ([0.0; 12], None::<u8>);
        for n in notes {
            let time = n.end().min(b) - n.start.max(a);
            if time > 0.0 {
                weights[(n.pitch % 12) as usize] += time * (0.5 + n.velocity as f64 / 254.0);
                if time >= grid * 0.2 && bass.is_none_or(|p| n.pitch < p) {
                    bass = Some(n.pitch);
                }
            }
        }
        let chord = Chord::detect(&weights, bass.map(|p| p % 12)).map(|c| c.0);
        match out.last_mut() {
            Some(last) if last.chord == chord => last.end = b,
            _ => out.push(ChordSpan { start: a, end: b, chord }),
        }
    }
    out
}

/// The keys that fit best, best first, with the share of note time inside each scale.
pub fn guess_keys(notes: &[Note]) -> Vec<(Key, f64)> {
    let mut w = [0.0f64; 12];
    for n in notes {
        w[(n.pitch % 12) as usize] += n.length;
    }
    let total: f64 = w.iter().sum();
    if total <= 0.0 {
        return vec![];
    }
    // Which notes a listener expects to hear often in a major or minor key (Krumhansl).
    const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
    const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.6, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];
    let corr = |profile: &[f64; 12], root: usize| {
        let (mw, mp) = (total / 12.0, profile.iter().sum::<f64>() / 12.0);
        let (mut xy, mut xx, mut yy) = (0.0, 0.0, 0.0);
        for i in 0..12 {
            let (x, y) = (w[(root + i) % 12] - mw, profile[i] - mp);
            xy += x * y;
            xx += x * x;
            yy += y * y;
        }
        xy / (xx * yy).sqrt().max(1e-9)
    };
    let mut out: Vec<(Key, f64, f64)> = vec![];
    for root in 0..12u8 {
        for (scale, profile) in [(Scale::Major, &MAJOR), (Scale::Minor, &MINOR)] {
            let key = Key { root, scale };
            let inside: f64 = (0..12u8).filter(|p| key.contains(*p)).map(|p| w[p as usize]).sum();
            out.push((key, inside / total, corr(profile, root as usize)));
        }
    }
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out.into_iter().take(4).map(|(k, inside, _)| (k, inside)).collect()
}

/// Long notes that rub against the harmony, in plain words.
pub fn clashes(notes: &[Note], spans: &[ChordSpan], flats: bool) -> Vec<(f64, String)> {
    let mut out = vec![];
    for n in notes.iter().filter(|n| n.length >= 0.75) {
        // People play a little before or after the beat they mean.
        let on_beat = (n.start - n.start.round()).abs() < 0.05 && n.start.round() as i64 % 2 == 0;
        let meant = if on_beat { n.start.round() } else { n.start };
        let Some(span) = spans.iter().find(|s| s.start <= meant + 1e-6 && meant < s.end) else { continue };
        let Some(chord) = span.chord else { continue };
        let classes = chord.classes();
        let pc = n.pitch % 12;
        if on_beat && !classes.contains(&pc) && classes.iter().any(|c| (pc + 12 - c) % 12 == 1) {
            out.push((n.start, format!("{} is a half step above a note of {}", note_name(n.pitch, flats), chord.name(flats))));
        }
    }
    out
}
