//! Which track hides which: how much of what each one plays disappears under the others, where, and in which region.
//!
//! In each critical band a track is hidden by as much as the others' threshold lies above it, up to 20 dB, as in the
//! cross-adaptive masking metric described by Parker and Fenton (2021, arXiv 2103.12152). The threshold is a simple one: every
//! band also covers its neighbours, more so upwards. Left and right are taken together, so two tracks far apart to the sides hide
//! each other less than this says.

use std::fmt::Write;

use kanade_core::{Id, Result, SongId, fail};
use kanade_engine::Request;
use kanade_engine::render::Stereo;
use kanade_export::listen::power;

use crate::Studio;

/// Borders of the critical bands, in Hz (Zwicker).
const EDGES: [f32; 25] = [20.0, 100.0, 200.0, 300.0, 400.0, 510.0, 630.0, 770.0, 920.0, 1080.0, 1270.0, 1480.0, 1720.0, 2000.0, 2320.0, 2700.0, 3150.0, 3700.0, 4400.0, 5300.0, 6400.0, 7700.0, 9500.0, 12000.0, 15500.0];
const BANDS: usize = EDGES.len() - 1;
/// How far a threshold lies below what causes it, in dB: between a pure tone (about 15 and more) and noise (about 6).
const BELOW: f32 = 10.0;
/// What each further band loses, downwards and upwards.
const DOWN: f32 = 27.0;
const UP: f32 = 12.0;
/// This far above, a band is hidden entirely.
const MOST: f32 = 20.0;
/// Looked at this often a second.
const PACE: f64 = 8.0;

pub type Bands = [f32; BANDS];

/// One track under all others.
#[derive(Debug, Clone, PartialEq)]
pub struct Covered {
    pub track: Id,
    pub name: String,
    /// How much of it is hidden while it plays, from 0 to 1.
    pub hidden: f32,
    /// Who hides it, with their share of that, the largest first.
    pub by: Vec<(Id, String, f32)>,
    /// The region where most of it is lost, in Hz.
    pub region: (f32, f32),
    /// The beats where it is hidden most, and how much there.
    pub worst: (f64, f64, f32),
}

fn bands(s: &Stereo, rate: u32, columns: usize) -> Vec<Bands> {
    let power = power(s, columns);
    power.into_iter().map(|c| {
        let hz = rate as f32 / 2.0 / c.len() as f32;
        std::array::from_fn(|b| c[((EDGES[b] / hz).round() as usize).min(c.len())..((EDGES[b + 1] / hz).round() as usize).min(c.len())].iter().sum())
    }).collect()
}

/// What a sound leaves for others to be heard above, in each band.
fn threshold(e: &Bands) -> Bands {
    std::array::from_fn(|b| (0..BANDS).map(|m| {
        let away = b as f32 - m as f32;
        e[m] * 10f32.powf(-(BELOW + if away < 0.0 { -away * DOWN } else { away * UP }) / 10.0)
    }).sum())
}

/// Each track's share that is hidden, moment by moment, and by whom. Works on power in bands: `[track][moment][band]`.
fn hidden(all: &[Vec<Bands>]) -> Vec<Vec<(f32, f32, Vec<f32>, Bands)>> {
    let moments = all.first().map_or(0, Vec::len);
    let over: Vec<Vec<Bands>> = all.iter().map(|t| t.iter().map(threshold).collect()).collect();
    (0..all.len()).map(|t| {
        // What is 50 dB below its own loudest moment is its echo, not its playing.
        let sum = |m: usize| all[t][m].iter().sum::<f32>();
        let floor = (0..moments).map(sum).fold(0f32, f32::max) * 1e-5;
        (0..moments).map(|m| {
            let mut by = vec![0f32; all.len()];
            let mut lost: Bands = [0.0; BANDS];
            if sum(m) <= floor.max(1e-10) { return (0.0, 0.0, by, lost) }
            let mut whole = 0.0;
            for b in 0..BANDS {
                let e = all[t][m][b];
                // As the ear counts it: ten times the power is twice as loud.
                let weight = e.max(0.0).powf(0.3);
                whole += weight;
                let above: f32 = (0..all.len()).filter(|o| *o != t).map(|o| over[o][m][b]).sum();
                if above <= e || e <= 0.0 { continue }
                let share = (10.0 * (above / e).log10() / MOST).min(1.0) * weight;
                lost[b] = share;
                for (o, x) in by.iter_mut().enumerate().filter(|(o, _)| *o != t) { *x += share * over[o][m][b] / above }
            }
            (whole, lost.iter().sum(), by, lost)
        }).collect()
    }).collect()
}

impl Studio {
    /// How much of each track is hidden by the others, the most hidden first. Muted tracks are left out. `range` is in beats.
    pub fn covered(&self, song: SongId, range: Option<(f64, f64)>) -> Result<Vec<Covered>> {
        let p = self.song(song)?.project();
        let ids: Vec<Id> = p.rows().map(|t| t.id).collect();
        if ids.len() < 2 { return fail("The song needs at least two tracks for one to hide another") }
        let r = self.render(song, &Request { range, tail: 0.0, stems: ids, ..Default::default() }, |_| {})?;
        let seconds = r.sound[0].len() as f64 / r.rate as f64;
        let columns = ((seconds * PACE) as usize).clamp(1, 6000);
        let all = self.cores.share(&r.stems, |x| bands(&x.1, r.rate, columns));
        // Where each moment is, in beats, as the tempo may change.
        let clock = kanade_core::Clock::new(&p.tempo);
        let start = clock.seconds(range.map_or(0.0, |r| r.0));
        let beat = |m: usize| clock.beat(start + m as f64 / columns as f64 * seconds);
        let mut out = vec![];
        for ((id, _), moments) in r.stems.iter().zip(hidden(&all)) {
            let whole: f32 = moments.iter().map(|m| m.0).sum();
            if whole <= 0.0 { continue }
            let mut by = vec![0f32; all.len()];
            let mut lost: Bands = [0.0; BANDS];
            for m in &moments {
                by.iter_mut().zip(&m.2).for_each(|(a, b)| *a += b);
                lost.iter_mut().zip(&m.3).for_each(|(a, b)| *a += b);
            }
            let gone: f32 = lost.iter().sum();
            let mut by: Vec<_> = r.stems.iter().zip(by).filter(|(_, x)| *x > gone * 0.1 && *x > 0.0).map(|((o, _), x)| Ok((*o, p.track(*o)?.name.clone(), x / gone))).collect::<Result<_>>()?;
            by.sort_by(|a, b| b.2.total_cmp(&a.2));
            // The three neighbouring bands that lose most.
            let at = (0..BANDS - 2).max_by(|a, b| lost[*a..a + 3].iter().sum::<f32>().total_cmp(&lost[*b..b + 3].iter().sum())).unwrap_or(0);
            // Four beats at a time, to say where.
            let group = ((columns as f64 * 4.0 / (beat(columns) - beat(0)).max(1e-6)).round() as usize).max(1);
            // Only where it plays long enough to be missed.
            let part = |g: &[(f32, f32, Vec<f32>, Bands)]| (g.iter().map(|m| m.0).sum::<f32>(), g.iter().map(|m| m.1).sum::<f32>());
            let usual = whole / moments.len().div_ceil(group) as f32;
            let worst = moments.chunks(group).enumerate().map(|(i, g)| (i, part(g))).filter(|(_, (w, _))| *w > usual * 0.3).map(|(i, (w, l))| (i, l / w)).max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((0, 0.0));
            out.push(Covered {
                track: *id, name: p.track(*id)?.name.clone(), hidden: gone / whole, by, region: (EDGES[at], EDGES[at + 3]),
                worst: (beat(worst.0 * group).round(), beat(((worst.0 + 1) * group).min(columns)).round(), worst.1),
            });
        }
        out.sort_by(|a, b| b.hidden.total_cmp(&a.hidden));
        Ok(out)
    }
}

/// A line for each track. What to do about it is left to whoever knows which one matters.
pub fn words(l: &[Covered]) -> String {
    if l.is_empty() { return "Everything is silent here".into() }
    let mut t = "How much of each track is hidden by the others while it plays:".to_owned();
    for c in l {
        let _ = write!(t, "\n  {}: {:.0}%", c.name, c.hidden * 100.0);
        if c.hidden < 0.05 { continue }
        let by = c.by.iter().take(3).map(|b| format!("{} {:.0}%", b.1, b.2 * 100.0)).collect::<Vec<_>>().join(", ");
        let _ = write!(t, ", mostly at {:.0} to {:.0} Hz, by {by}. Worst from beat {} to {}: {:.0}%", c.region.0, c.region.1, crate::text::num(c.worst.0), crate::text::num(c.worst.1), c.worst.2 * 100.0);
    }
    t + "\nFar and accompanying tracks may be hidden in part; what leads should not. Helps: another octave, less at the same moments, a lower level, or an equalizer cut in the hiding track in that region"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(band: usize, db: f32) -> Vec<Bands> {
        let mut b = [0f32; BANDS];
        b[band] = 10f32.powf(db / 10.0);
        vec![b; 4]
    }

    #[test]
    fn loud_neighbours_hide_and_far_ones_do_not() {
        let share = |all: &[Vec<Bands>]| { let h = &hidden(all)[0][0]; h.1 / h.0 };
        // Alone, equally loud, and under something 40 dB louder.
        assert_eq!(share(&[at(8, -20.0)]), 0.0);
        assert_eq!(share(&[at(8, -20.0), at(8, -20.0)]), 0.0);
        assert!(share(&[at(8, -50.0), at(8, -10.0)]) > 0.99);
        // Upwards it reaches further than downwards.
        let (up, down) = (share(&[at(10, -50.0), at(8, -10.0)]), share(&[at(6, -50.0), at(8, -10.0)]));
        assert!(up > 0.2 && down == 0.0, "{up} {down}");
        // The louder of two is the one to blame.
        let h = &hidden(&[at(8, -50.0), at(8, -10.0), at(8, -20.0)])[0][0];
        assert!(h.2[1] > h.2[2] * 5.0 && h.2[0] == 0.0, "{:?}", h.2);
    }
}
