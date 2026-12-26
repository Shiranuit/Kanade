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

/// One recording for the whole keyboard, and whether its note could be told.
pub fn from_sound(file: &Path) -> Result<(Zone, bool)> {
    let s = kanade_engine::Sample::read(file)?;
    let heard = note_heard(&s.left, s.rate as f32);
    let named = note_in(&file.file_stem().unwrap_or_default().to_string_lossy()).map(f32::from);
    // The name says which octave is meant, the sound how well it is in tune.
    let root = match (named, heard) {
        (Some(n), Some(h)) if ((h - n + 6.0).rem_euclid(12.0) - 6.0).abs() < 1.0 => Some(n + (h - n + 6.0).rem_euclid(12.0) - 6.0),
        (Some(n), _) => Some(n),
        (None, h) => h,
    };
    Ok((Zone { path: file.to_owned(), root: root.unwrap_or(60.0), ..Default::default() }, root.is_some()))
}

/// The same, but the recordings are listened to when nobody says by how many octaves their names are off.
/// Also tells what was put right, in words.
pub fn from_folder_heard(folder: &Path, octaves: Option<i32>) -> Result<(Vec<Zone>, String)> {
    let zones = from_folder(folder, octaves.unwrap_or(0))?;
    if octaves.is_some() || zones.len() < 3 { return Ok((zones, String::new())) }
    // A few from low to high. Very low and very high notes are easily mistaken.
    let some: Vec<&Zone> = zones.iter().filter(|z| (36.0..=84.0).contains(&z.root)).collect();
    let some: Vec<&&Zone> = some.iter().step_by((some.len() / 5).max(1)).collect();
    let off: Vec<i32> = some.iter().filter_map(|z| { let s = kanade_engine::Sample::read(&z.path).ok()?; let by = note_heard(&s.left, s.rate as f32)? - z.root; ((by / 12.0 - (by / 12.0).round()).abs() < 0.08).then_some((by / 12.0).round() as i32) }).collect();
    let Some(&by) = off.first().filter(|x| **x != 0 && off.len() >= 3 && off.iter().all(|o| o == *x)) else { return Ok((zones, String::new())) };
    let way = if by > 0 { "higher" } else { "lower" };
    Ok((from_folder(folder, by)?, format!("The recordings sound {} {way} than their names say, so they were moved. ", if by.abs() == 1 { "an octave".into() } else { format!("{} octaves", by.abs()) })))
}

/// Puts recordings right that sound off their key. Tells what was done and what it left alone.
pub fn tune(zones: &[Zone], heard: &[Option<f32>]) -> (Vec<Zone>, Vec<String>) {
    let name = |z: &Zone| z.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let octaves = |z: &Zone, h: f32| ((h - z.root) / 12.0).round();
    let all: Vec<f32> = zones.iter().zip(heard).filter_map(|(z, h)| Some(octaves(z, (*h)?))).collect();
    let mut said = vec![];
    // Moving everything needs nearly all of them to agree.
    let whole = all.first().copied().filter(|x| *x != 0.0 && all.len() >= 2.min(zones.len()) && all.iter().filter(|o| *o == x).count() * 5 >= all.len() * 4).unwrap_or(0.0);
    if whole != 0.0 { said.push(format!("all recordings moved by {} {}", whole.abs(), if whole.abs() == 1.0 { "octave" } else { "octaves" })) }
    let (mut fine, mut most) = (0, 0f32);
    let out = zones.iter().zip(heard).map(|(z, h)| {
        let mut z = z.clone();
        z.root += whole * 12.0;
        let key = |k: u8, end: u8| if k == end { k } else { (k as i32 + whole as i32 * 12).clamp(0, 127) as u8 };
        if !z.one_shot { (z.low_key, z.high_key) = (key(z.low_key, 0), key(z.high_key, 127)) }
        if let Some(h) = h {
            let by = h - z.root;
            if by.abs() < 0.9 {
                if by.abs() >= 0.05 { fine += 1; most = most.max(by.abs()); z.root = *h }
            } else {
                said.push(format!("{} sounds like {}, though it should be {}: left alone, please listen", name(&z), kanade_core::theory::note_name(h.round().clamp(0.0, 127.0) as u8, false), kanade_core::theory::note_name(z.root.round() as u8, false)));
            }
        }
        z
    }).collect();
    if fine > 0 { said.push(format!("{fine} of {} recordings tuned, by up to {:.0} hundredths of a semitone", zones.len(), most * 100.0)) }
    let deaf = heard.iter().filter(|h| h.is_none()).count();
    if deaf > 0 { said.push(format!("{deaf} without a clear note left alone")) }
    (out, said)
}

/// The loudest twentieth of a second of a recording, in dB.
pub fn loudest(s: &kanade_engine::Sample) -> f32 {
    let n = (s.rate as usize / 20).max(1);
    let most = s.left.chunks(n).zip(s.right.chunks(n)).map(|(a, b)| a.iter().chain(b).map(|x| x * x).sum::<f32>() / (2 * a.len()) as f32).fold(0f32, f32::max);
    10.0 * most.max(1e-10).log10()
}

/// Seconds that pass before a recording really sounds.
pub fn late(s: &kanade_engine::Sample) -> f32 {
    let n = (s.rate as usize / 100).max(1);
    let l: Vec<f32> = s.left.chunks(n).zip(s.right.chunks(n)).take(300).map(|(a, b)| a.iter().chain(b).map(|x| x * x).sum::<f32>() / (2 * a.len()) as f32).collect();
    let most = l.iter().copied().fold(0f32, f32::max);
    l.iter().position(|x| *x > most * 0.12).unwrap_or(0) as f32 * 0.01
}

/// Leaves out slow beginnings, so that notes speak when they are played.
pub fn prompt(zones: &mut [Zone], late: &[Option<f32>]) -> Vec<String> {
    let (mut count, mut most) = (0, 0f32);
    for (z, l) in zones.iter_mut().zip(late) {
        // What is left of it still sounds like a beginning.
        let Some(skip) = l.map(|l| l - 0.04).filter(|l| *l > 0.03 && (*l - z.skip).abs() > 0.005) else { continue };
        z.skip = (skip * 100.0).round() / 100.0;
        (count, most) = (count + 1, most.max(skip));
    }
    if count == 0 { vec![] } else { vec![format!("{count} of {} recordings begin sooner, by up to {most:.1} s", zones.len())] }
}

/// Makes notes equally loud that are struck equally hard. Recordings of stronger playing stay louder than those of softer.
pub fn even(zones: &mut [Zone], levels: &[Option<f32>]) -> Vec<String> {
    let middle = |z: &Zone| (z.low_velocity as f32 + z.high_velocity as f32) / 2.0;
    let median = |mut l: Vec<f32>| { l.sort_by(f32::total_cmp); l.get(l.len() / 2).copied() };
    let own = |z: &Zone, l: &Option<f32>| l.filter(|l| *l > -80.0).map(|l| l + z.gain_db);
    // How much louder a step of strength is, from notes that have several recordings.
    let steps: Vec<f32> = zones.iter().enumerate().flat_map(|(i, a)| zones[i + 1..].iter().zip(&levels[i + 1..]).filter(|(b, _)| b.low_key == a.low_key && middle(b) > middle(a) + 1.0).filter_map(move |(b, l)| Some((own(b, l)? - own(a, &levels[i])?) / (middle(b) - middle(a)))).collect::<Vec<_>>()).collect();
    let step = median(steps).unwrap_or(0.0).clamp(0.0, 0.4);
    let Some(want) = median(zones.iter().zip(levels).filter_map(|(z, l)| Some(own(z, l)? - step * (middle(z) - 64.0))).collect()) else { return vec![] };
    let (mut count, mut most) = (0, 0f32);
    for (z, l) in zones.iter_mut().zip(levels) {
        let Some(l) = own(z, l) else { continue };
        let by = (want + step * (middle(z) - 64.0) - l).clamp(-24.0, 24.0);
        if by.abs() < 1.0 { continue }
        // Rounded, as nobody hears a tenth.
        z.gain_db = ((z.gain_db + by) * 10.0).round() / 10.0;
        (count, most) = (count + 1, most.max(by.abs()));
    }
    if count == 0 { vec![] } else { vec![format!("{count} of {} recordings evened out, by up to {most:.0} dB", zones.len())] }
}

/// The note of a steady sound, as a key number with fractions. `None` for noise and drums.
pub fn note_heard(x: &[f32], rate: f32) -> Option<f32> {
    let window = (rate * 0.06) as usize;
    let (shortest, longest) = (((rate / 4800.0) as usize).max(2), (rate / 26.0) as usize);
    let peak = x.iter().fold(0f32, |a, b| a.max(b.abs()));
    if peak < 1e-4 || x.len() < window + longest + 2 {
        return None;
    }
    // Several places after the attack, each comparing the sound with itself a moment later.
    let first = x.iter().position(|v| v.abs() > peak * 0.3).unwrap_or(0) + (rate * 0.04) as usize;
    let mut found: Vec<f32> = vec![];
    for at in (first..).step_by((rate * 0.05) as usize).take(16) {
        let Some(part) = x.get(at..at + window + longest + 1) else { break };
        // How different the two are, compared with the average of all shorter distances.
        let mut sum = 0f32;
        let d: Vec<f32> = (1..=longest).map(|lag| {
            let e: f32 = (0..window).step_by(2).map(|i| (part[i] - part[i + lag]).powi(2)).sum();
            sum += e;
            if sum > 0.0 { e * lag as f32 / sum } else { 1.0 }
        }).collect();
        // The first valley that is deep enough. Its floor may lie between two samples.
        let floor = |i: usize| { let (a, b, c) = (d[i - 1], d[i], d[i + 1]); b - if a + c - 2.0 * b > 1e-9 { (a - c).powi(2) / (8.0 * (a + c - 2.0 * b)) } else { 0.0 } };
        let Some(i) = (shortest..longest - 1).find(|i| d[*i] <= d[*i - 1] && d[*i] < d[*i + 1] && floor(*i) < 0.12) else { continue };
        // The lowest point near a distance, between the samples too.
        let dip = |near: f32, reach: usize| {
            let m = near.round() as usize;
            let i = (m.saturating_sub(reach).max(1)..=(m + reach).min(longest - 2)).min_by(|a, b| d[*a].total_cmp(&d[*b]))?;
            let (a, b, c) = (d[i - 1], d[i], d[i + 1]);
            Some((i as f32 + if a + c - 2.0 * b > 1e-9 { ((a - c) / (2.0 * (a + c - 2.0 * b))).clamp(-0.5, 0.5) } else { 0.0 }, b))
        };
        let Some((mut turn, mut left)) = dip(i as f32, 0).map(|x| (x.0 + 1.0, x.1)) else { continue };
        // Where the lowest tone is weak, its overtones alone nearly repeat after a half or a third of the way.
        for k in [2.0, 3.0] {
            if left > 0.02 && turn * k < longest as f32 - 3.0 && let Some((at, b)) = dip(turn * k - 1.0, 2) && b < left * 0.2 { (turn, left) = (at + 1.0, b); break }
        }
        // High tones turn within a few samples. Many turns together tell their length much more exactly.
        for k in 2..=12 {
            let k = k as f32;
            if turn * k > longest as f32 - 3.0 { break }
            let Some((at, b)) = dip(turn * k - 1.0, 1) else { break };
            if b > left.max(0.02) * 2.5 { break }
            turn = (at + 1.0) / k;
        }
        found.push(69.0 + 12.0 * (rate / turn / 440.0).log2());
    }
    found.sort_by(f32::total_cmp);
    let middle = *found.get(found.len() / 2)?;
    // Only when most places agree.
    (found.len() >= 3 && found.iter().filter(|f| (*f - middle).abs() < 0.6).count() * 3 >= found.len() * 2).then_some(middle)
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
    fn the_note_of_a_sound_is_heard() {
        let rate = 44100.0;
        for (key, buzz) in [(40.0, 1), (57.3, 6), (69.0, 3), (84.0, 2)] {
            let hz = 440.0 * 2f32.powf((key - 69.0) / 12.0);
            let x: Vec<f32> = (0..44100).map(|i| (1..=buzz).map(|h| (i as f32 / rate * hz * h as f32 * std::f32::consts::TAU).sin() / h as f32).sum::<f32>() * 0.3).collect();
            let heard = note_heard(&x, rate).unwrap_or(0.0);
            assert!((heard - key).abs() < 0.1, "{key}: {heard}");
        }
        let mut n = 1u32;
        let noise: Vec<f32> = (0..44100).map(|_| { n ^= n << 13; n ^= n >> 17; n ^= n << 5; n as f32 / u32::MAX as f32 - 0.5 }).collect();
        assert_eq!(note_heard(&noise, rate), None);
    }

    #[test]
    fn names_are_understood() {
        for (name, note) in [("Violin_C#4_v2_rr1", Some(61)), ("koto-D4-mf", Some(62)), ("Flute_expvib_A3_v1_1", Some(57)), ("SusVib_Bb5_f", Some(82)), ("PianoG2", Some(43)), ("Taiko_hit_2", None), ("F-1_low", Some(5)), ("Bass drum", None)] {
            assert_eq!(note_in(name), note, "{name}");
        }
        assert!(layer_in("a_mf_1") < layer_in("a_ff_1") && layer_in("x_v3") == Some(3) && layer_in("plain").is_none());
    }
}
