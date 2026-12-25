//! Who made the sounds in a song, and what may be done with them.

use std::path::Path;

use serde::{Deserialize, Serialize};

/// Where some sounds come from. Written by the user or an assistant, or read from a file that lies beside them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    /// Names of files, or of plugins. Without folders, so that it stays true when the song moves.
    pub of: Vec<String>,
    pub title: String,
    pub maker: String,
    /// Such as "CC0" or "CC BY 4.0".
    pub licence: String,
    pub link: String,
    pub note: String,
}

impl Origin {
    pub fn is_empty(&self) -> bool {
        [&self.title, &self.maker, &self.licence, &self.link, &self.note].iter().all(|x| x.trim().is_empty())
    }
    /// Is this file, which may have been packed into a song, one of these?
    pub fn holds(&self, name: &str) -> bool {
        let packed = name.split_once('-').filter(|(n, _)| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit())).map(|x| x.1);
        self.of.iter().any(|o| o.eq_ignore_ascii_case(name) || packed.is_some_and(|p| o.eq_ignore_ascii_case(p)))
    }
    pub fn terms(&self) -> Terms {
        Terms::of(&self.licence)
    }
}

/// What the usual licences ask for, in short. The licence itself decides.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Terms {
    /// Nothing is known about it.
    pub unknown: bool,
    /// The maker must be named.
    pub credit: bool,
    /// Not in anything that earns money.
    pub no_sale: bool,
    /// It may not be changed, and a song changes it.
    pub no_changes: bool,
    /// What is made with it must be shared under the same licence.
    pub alike: bool,
}

impl Terms {
    pub fn of(licence: &str) -> Self {
        let l = licence.to_lowercase().replace(['_', '-'], " ");
        let words: Vec<&str> = l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let has = |w: &str| words.contains(&w);
        let mut t = Self::default();
        if has("cc0") || l.contains("public domain") || l.contains("own recording") || l.contains("recorded in kanade") { return t }
        if has("cc") || l.contains("creative commons") {
            t.credit = true;
            t.no_sale = has("nc") || l.contains("noncommercial") || l.contains("non commercial");
            t.no_changes = has("nd") || l.contains("noderiv");
            t.alike = has("sa") || l.contains("share alike") || l.contains("sharealike");
            return t;
        }
        if has("mit") || has("bsd") || has("apache") || has("isc") { t.credit = true; return t }
        t.unknown = true;
        t
    }
    pub fn words(&self) -> &'static str {
        match self {
            Self { unknown: true, .. } => "read its terms",
            Self { no_sale: true, .. } => "not in anything that earns money, and the maker must be named",
            Self { no_changes: true, .. } => "may not be changed, and the maker must be named",
            Self { alike: true, .. } => "the maker must be named, and what is made with it shared alike",
            Self { credit: true, .. } => "the maker must be named",
            _ => "free for everything",
        }
    }
}

/// Finds the licence in the text of a licence or readme file.
pub fn read_licence(text: &str) -> Option<String> {
    let start: String = text.chars().take(30_000).collect::<String>().to_lowercase();
    let l = start.split_whitespace().collect::<Vec<_>>().join(" ");
    let has = |w: &str| l.contains(w);
    if has("cc0") || has("publicdomain/zero") || has("creative commons zero") { return Some("CC0".into()) }
    let number = |after: &str| l.split(after).nth(1).and_then(|r| r.trim_start_matches([' ', '/', '-', 'v']).split(|c: char| !c.is_ascii_digit() && c != '.').next()).map(|n| n.trim_end_matches('.').to_owned()).filter(|n| !n.is_empty() && n.len() < 5);
    // The longest names first, since the short ones are parts of them.
    for (kind, words) in [
        ("BY-NC-SA", ["by-nc-sa", "attribution-noncommercial-sharealike"]), ("BY-NC-ND", ["by-nc-nd", "attribution-noncommercial-noderivatives"]),
        ("BY-NC", ["by-nc", "attribution-noncommercial"]), ("BY-SA", ["by-sa", "attribution-sharealike"]), ("BY-ND", ["by-nd", "attribution-noderivatives"]),
        ("BY", ["creative commons attribution", "licenses/by"]), ("BY", ["cc by", "cc-by"]),
    ] {
        for w in words { if has(w) { return Some(format!("CC {kind}{}", number(w).map_or(String::new(), |n| format!(" {n}")))) } }
    }
    if has("mit license") || has("mit licence") || has("permission is hereby granted, free of charge") { return Some("MIT".into()) }
    if has("public domain") { return Some("Public domain".into()) }
    if has("gnu lesser general public") || has("lgpl") { return Some("LGPL".into()) }
    if has("gnu general public") || has("gpl") { return Some("GPL".into()) }
    if has("royalty free") || has("royalty-free") { return Some("Royalty free, own terms".into()) }
    None
}

/// The rights and the maker that a SoundFont says about itself.
pub fn read_font(path: &Path) -> Option<Origin> {
    use std::io::Read;
    let mut data = vec![];
    std::fs::File::open(path).ok()?.take(64 << 10).read_to_end(&mut data).ok()?;
    if data.get(..4)? != b"RIFF" || data.get(8..12)? != b"sfbk" || data.get(12..16)? != b"LIST" || data.get(20..24)? != b"INFO" { return None }
    let size = |at: usize| Some(u32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as usize);
    let end = 20 + size(16)?;
    let (mut at, mut o) = (24, Origin::default());
    while at + 8 <= end.min(data.len()) {
        let long = size(at + 4)?;
        let text = data.get(at + 8..(at + 8 + long).min(data.len()))?;
        let text = String::from_utf8_lossy(text).trim_end_matches('\0').trim().to_owned();
        match &data[at..at + 4] { b"INAM" => o.title = text, b"IENG" => o.maker = text, b"ICOP" => o.note = text, _ => {} }
        at += 8 + long + long % 2;
    }
    o.licence = read_licence(&o.note).unwrap_or_default();
    Some(o).filter(|o| !o.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn licences_are_recognized() {
        let is = |t: &str, l: &str| assert_eq!(read_licence(t).as_deref(), Some(l), "{t}");
        is("Creative Commons Legal Code\n\nCC0 1.0 Universal", "CC0");
        is("Licensed under CC BY-NC-SA 4.0.", "CC BY-NC-SA 4.0");
        is("https://creativecommons.org/licenses/by/3.0/", "CC BY 3.0");
        is("This work is under a Creative Commons\nAttribution 4.0 International", "CC BY 4.0");
        is("shared under the MIT license as described", "MIT");
        assert_eq!(read_licence("Thank you for downloading"), None);
        assert!(Terms::of("CC BY-NC 4.0").no_sale && !Terms::of("CC BY 4.0").no_sale && Terms::of("CC BY 4.0").credit);
        assert!(Terms::of("Shop terms").unknown && Terms::of("CC0") == Terms::default());
        let o = Origin { of: vec!["Koto-A.wav".into()], ..Default::default() };
        assert!(o.holds("koto-a.wav") && o.holds("0012-Koto-A.wav") && !o.holds("A.wav"));
    }
}
