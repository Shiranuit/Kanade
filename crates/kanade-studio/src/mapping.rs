//! Turns a folder of recordings into a playable instrument by reading the file names.

use std::path::{Path, PathBuf};

use kanade_core::theory::parse_note;
use kanade_core::{Result, Zone, fail};

pub const ENDINGS: [&str; 8] = ["wav", "flac", "ogg", "mp3", "aif", "aiff", "m4a", "aac"];

pub fn is_sound(p: &Path) -> bool {
    p.extension().is_some_and(|e| ENDINGS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// The last thing in a name that reads like a note: `Violin_C#4_v2_rr1` gives C#4.
fn note_in(name: &str) -> Option<u8> {
    // A minus belongs to a note only between its letter and its octave, as in F-1.
    let all: Vec<char> = name.chars().collect();
    let name: String = (0..all.len()).map(|i| if all[i] == '-' && !(i > 0 && matches!(all[i - 1], 'A'..='G' | '#') && all.get(i + 1).is_some_and(char::is_ascii_digit)) { ' ' } else { all[i] }).collect();
    name.split(|c: char| !(c.is_alphanumeric() || c == '#' || c == '-')).rev().flat_map(|w| {
        // `FluteA3` too: a note right after other letters.
        let start = w.char_indices().rev().find(|(_, c)| ('A'..='G').contains(c)).map(|x| x.0);
        [Some(w), start.map(|i| &w[i..])]
    }).flatten().find_map(|w| {
        let digits = w.trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '#');
        let real = w.starts_with(|c: char| ('A'..='G').contains(&c) || ('a'..='g').contains(&c)) && digits.trim_start_matches('-').len() == 1 && w.len() - digits.len() <= 2;
        real.then(|| parse_note(w).ok()).flatten()
    })
}

/// How hard it was played, as far as the name tells.
fn layer_in(name: &str) -> Option<u32> {
    let order = ["ppp", "pp", "p", "mp", "mf", "f", "ff", "fff"];
    name.split(|c: char| !c.is_alphanumeric()).find_map(|w| {
        let w = w.to_lowercase();
        order.iter().position(|o| *o == w).map(|i| i as u32).or_else(|| w.strip_prefix("vel").or(w.strip_prefix('v'))?.parse().ok())
    })
}

/// Zones for all recordings directly inside `folder`. `octaves` corrects names that are off.
pub fn from_folder(folder: &Path, octaves: i32) -> Result<Vec<Zone>> {
    let list = std::fs::read_dir(folder).map_err(|e| kanade_core::Error(format!("{} cannot be read: {e}", folder.display())))?;
    let mut files: Vec<PathBuf> = list.flatten().map(|e| e.path()).filter(|p| is_sound(p)).collect();
    files.sort();
    let mut found: Vec<(u8, u32, PathBuf)> = vec![];
    for f in files {
        let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(n) = note_in(&name) {
            let n = (n as i32 + octaves * 12).clamp(0, 127) as u8;
            let layer = layer_in(&name).unwrap_or(0);
            // The first take of each note and strength is enough.
            if !found.iter().any(|x| x.0 == n && x.1 == layer) {
                found.push((n, layer, f));
            }
        }
    }
    if found.is_empty() {
        return fail(format!("No recordings with a note in their name, such as Koto_D4.wav, in {}", folder.display()));
    }
    let mut roots: Vec<u8> = found.iter().map(|x| x.0).collect();
    roots.sort();
    roots.dedup();
    let mut zones = vec![];
    for (i, &root) in roots.iter().enumerate() {
        // Each recording covers the keys closest to it.
        let low = if i == 0 { 0 } else { ((roots[i - 1] as u16 + root as u16) / 2 + 1) as u8 };
        let high = roots.get(i + 1).map_or(127, |next| ((root as u16 + *next as u16) / 2) as u8);
        let mut layers: Vec<&(u8, u32, PathBuf)> = found.iter().filter(|x| x.0 == root).collect();
        layers.sort_by_key(|x| x.1);
        let n = layers.len();
        for (k, l) in layers.iter().enumerate() {
            zones.push(Zone { path: l.2.clone(), root: root as f32, low_key: low, high_key: high, low_velocity: if k == 0 { 0 } else { (k * 128 / n) as u8 }, high_velocity: ((k + 1) * 128 / n - 1) as u8, ..Default::default() });
        }
    }
    Ok(zones)
}

/// Drum sounds side by side on the keyboard from `first` up, each playing to its end.
pub fn drums(files: &[PathBuf], first: u8) -> Vec<Zone> {
    files.iter().zip(first..=127).map(|(f, key)| Zone { path: f.clone(), root: key as f32, low_key: key, high_key: key, one_shot: true, ..Default::default() }).collect()
}

/// Every sound in a SoundFont: bank, program, name. Bank 128 holds drum kits.
pub fn font_sounds(file: std::fs::File) -> Result<Vec<(i32, i32, String)>> {
    let font = kanade_engine::instruments::load_font(file)?;
    let mut list: Vec<(i32, i32, String)> = font.get_presets().iter().map(|p| (p.get_bank_number(), p.get_patch_number(), p.get_name().trim().to_owned())).collect();
    list.sort();
    Ok(list)
}

/// Sound files, SoundFonts and folders below `folder` whose path contains every word of `search`.
pub fn find(folder: &Path, search: &str, most: usize) -> Result<Vec<PathBuf>> {
    if !folder.is_dir() {
        return fail(format!("{} is not a folder", folder.display()));
    }
    let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_owned).collect();
    let (mut out, mut open) = (vec![], vec![folder.to_owned()]);
    while let Some(d) = open.pop() {
        let mut list: Vec<PathBuf> = std::fs::read_dir(&d).into_iter().flatten().flatten().map(|e| e.path()).collect();
        list.sort();
        for p in list {
            let inside = p.strip_prefix(folder).unwrap_or(&p).to_string_lossy().to_lowercase();
            let wanted = words.iter().all(|w| inside.contains(w));
            if p.is_dir() {
                open.push(p);
            } else if wanted && (is_sound(&p) || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("sf2"))) {
                out.push(p);
                if out.len() >= most {
                    return Ok(out);
                }
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_understood() {
        for (name, note) in [("Violin_C#4_v2_rr1", Some(61)), ("koto-D4-mf", Some(62)), ("Flute_expvib_A3_v1_1", Some(57)), ("SusVib_Bb5_f", Some(82)), ("PianoG2", Some(43)), ("Taiko_hit_2", None), ("F-1_low", Some(5)), ("Bass drum", None)] {
            assert_eq!(note_in(name), note, "{name}");
        }
        assert!(layer_in("a_mf_1") < layer_in("a_ff_1") && layer_in("x_v3") == Some(3) && layer_in("plain").is_none());
    }
}
