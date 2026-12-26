//! How an instrument answers: the same notes played softly, normally and hard, from low to high. Real instruments get
//! brighter as well as louder, and stay themselves over their whole range.

use kanade_core::{Id, Instrument, Result, SongId, fail, theory::note_name};

use crate::Studio;
use crate::timbre::{Sound, Trial, study};

pub const STRENGTHS: [u8; 3] = [40, 80, 120];

/// One note at one strength.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// Its loudest moment, in dB.
    pub level: f32,
    /// The middle of the sound, as many times higher than the note.
    pub bright: f32,
    /// Seconds until it is there.
    pub attack: f32,
}

#[derive(Debug, Clone, Default)]
pub struct Reaction {
    /// Each key, soft, normal and hard. None where nothing sounds.
    pub rows: Vec<(u8, [Option<Cell>; 3])>,
}

fn octaves(a: f32, b: f32) -> f32 {
    (b.max(1e-3) / a.max(1e-3)).log2()
}

impl Reaction {
    /// Louder by how many dB, and brighter by how many octaves, from soft to hard. The middle of all keys.
    pub fn answer(&self) -> Option<(f32, f32)> {
        let middle = |mut l: Vec<f32>| { l.sort_by(f32::total_cmp); l.get(l.len() / 2).copied() };
        let pairs: Vec<(Cell, Cell)> = self.rows.iter().filter_map(|r| Some((r.1[0]?, r.1[2]?))).collect();
        Some((middle(pairs.iter().map(|p| p.1.level - p.0.level).collect())?, middle(pairs.iter().map(|p| octaves(p.0.bright, p.1.bright)).collect())?))
    }

    /// What stands out, each with what would help, if anything.
    pub fn remarks(&self) -> Vec<(String, String)> {
        let name = |k: u8| note_name(k, false);
        let mut out: Vec<(String, String)> = vec![];
        let mut say = |a: String, b: &str| out.push((a, b.to_owned()));
        let silent: Vec<String> = self.rows.iter().filter(|r| r.1.iter().all(Option::is_none)).map(|r| name(r.0)).collect();
        if !silent.is_empty() { say(format!("Silent at {}", silent.join(", ")), "keep the notes within its range") }
        if let Some((loud, bright)) = self.answer() {
            if loud < 4.0 { say(format!("Playing harder makes it only {loud:.0} dB louder: a tune will sound flat"), "let `velocity` act on its loudness") }
            else if loud > 30.0 { say(format!("From soft to hard it gains {loud:.0} dB: soft notes may get lost"), "let `velocity` act less on its loudness") }
            else { say(format!("Playing harder makes it {loud:.0} dB louder"), "") }
            if bright < 0.1 { say(if bright < -0.1 { "It gets darker when played harder".into() } else { "Its colour stays the same however hard it is played, as an organ's does. Most played instruments get brighter".to_owned() }, "let `velocity` open a filter, or give the overtones more of it") }
            else { say(format!("and brighter by {bright:.1} octaves"), "") }
        }
        // Neighbours at normal strength: an instrument changes slowly from low to high.
        let row: Vec<(u8, Cell)> = self.rows.iter().filter_map(|r| Some((r.0, r.1[1]?))).collect();
        for w in row.windows(2) {
            let ((a, x), (b, y)) = (w[0], w[1]);
            let far = ((b - a) as f32 / 12.0).max(0.5);
            let (loud, bright) = (y.level - x.level, octaves(x.bright, y.bright));
            if loud.abs() > 7.0 * far { say(format!("{} is {:.0} dB {} than {}", name(b), loud.abs(), if loud > 0.0 { "louder" } else { "quieter" }, name(a)), "make its loudness depend less on the key, or even its recordings out") }
            // Higher notes have fewer overtones to hear, so growing purer is natural.
            if bright > 0.7 * far || bright < -1.6 * far { say(format!("Its colour jumps between {} and {}", name(a), name(b)), "tie its filter to the note (`hz`), or place its recordings closer together") }
        }
        if let (Some(low), Some(high)) = (row.first(), row.last()) && high.1.attack > low.1.attack * 1.5 + 0.02 {
            say(format!("{} takes longer to begin than {}: usually low notes are the slow ones", name(high.0), name(low.0)), "shorten its attack for high notes")
        }
        out
    }

    pub fn words(&self) -> String {
        let mut t = "note: soft | normal | hard, each with loudness, how many times higher than the note the middle of its sound lies, and time to begin\n".to_owned();
        for (k, l) in &self.rows {
            t += &format!("{}: {}\n", note_name(*k, false), l.iter().map(|c| c.map_or("silent".into(), |c| format!("{:.0} dB, {:.1}x, {:.0} ms", c.level, c.bright, c.attack * 1000.0))).collect::<Vec<_>>().join(" | "));
        }
        for (what, todo) in self.remarks() { t += &if todo.is_empty() { format!("- {what}\n") } else { format!("- {what}. Try: {todo}\n") } }
        t
    }
}

impl Studio {
    /// Plays five notes across the range, or `keys`, at three strengths, for nobody to hear.
    pub fn reaction(&self, id: SongId, track: Id, keys: &[u8]) -> Result<Reaction> {
        let p = self.song(id)?.project();
        let Some(i) = p.track(track)?.instrument().cloned() else { return fail("Only instruments can be tried note by note") };
        if crate::sources::is_kit(&i) { return fail("The keys of this instrument are different sounds, so they cannot be compared") }
        if keys.len() > 12 { return fail("At most 12 notes") }
        let mut keys = keys.to_vec();
        if keys.is_empty() {
            let used: Vec<u8> = p.clips.iter().filter(|c| c.track == track).filter_map(|c| p.pattern(c.pattern()?).ok()).flat_map(|q| q.notes.iter().map(|n| n.pitch)).collect();
            let (low, high) = match (used.iter().min(), used.iter().max(), &*i) {
                // At least two octaves, so that there is something to see.
                (Some(a), Some(b), _) => { let more = 24u8.saturating_sub(b - a).div_ceil(2); (a.saturating_sub(more), (b + more).min(127)) }
                (_, _, Instrument::Sampler { zones, .. }) if !zones.is_empty() => (zones.iter().map(|z| z.root.round() as u8).min().unwrap_or(36), zones.iter().map(|z| z.root.round() as u8).max().unwrap_or(84)),
                _ => (36, 84),
            };
            keys = (0..5).map(|k| (low as f32 + (high - low) as f32 * k as f32 / 4.0).round() as u8).collect();
        }
        keys.sort();
        keys.dedup();
        let mut rows: Vec<(u8, [Option<Cell>; 3])> = keys.iter().map(|k| (*k, [None; 3])).collect();
        for (n, velocity) in STRENGTHS.into_iter().enumerate() {
            let (rate, l) = self.try_raw(id, track, &Trial { keys: keys.clone(), seconds: 1.0, velocity, effects: false })?;
            let l = self.cores.share(&l, |(k, x)| study(x, rate, Some(1.0), Some(*k)));
            for (row, x) in rows.iter_mut().zip(l) {
                let hz = 440.0 * 2f32.powf((row.0 as f32 - 69.0) / 12.0);
                row.1[n] = x.filter(|x: &Sound| x.level > -90.0).map(|x| Cell { level: x.level, bright: x.centre / hz, attack: x.attack });
            }
            crate::jobs::tell((n + 1) as f32 / 3.0);
        }
        Ok(Reaction { rows })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stiff_instrument_is_told_from_a_living_one() {
        let c = |level: f32, bright: f32| Some(Cell { level, bright, attack: 0.02 });
        let stiff = Reaction { rows: vec![(48, [c(-10.0, 3.0), c(-9.0, 3.0), c(-8.0, 3.0)]), (60, [c(-22.0, 3.0), c(-20.0, 3.0), c(-19.5, 3.0)]), (72, [None; 3])] };
        let t = stiff.words();
        assert!(t.contains("only 2 dB louder") && t.contains("as an organ's does") && t.contains("C4 is 11 dB quieter than C3") && t.contains("Silent at C5"), "{t}");
        let alive = Reaction { rows: vec![(48, [c(-24.0, 2.5), c(-16.0, 3.0), c(-10.0, 4.0)]), (60, [c(-25.0, 2.0), c(-17.0, 2.5), c(-11.0, 3.5)])] };
        assert!(alive.remarks().iter().all(|r| r.1.is_empty()), "{}", alive.words());
    }
}
