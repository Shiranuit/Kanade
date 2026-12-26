//! Writes a song to memory, faster than real time where it can.

use kanade_core::{Id, Project, Result, fail};

use crate::mixer::Mixer;
use crate::plan::{Builder, Host};
use crate::unit::BLOCK;

#[derive(Debug, Clone)]
pub struct Request {
    pub rate: u32,
    /// In beats. The whole song when empty.
    pub range: Option<(f64, f64)>,
    /// Where the whole song ends, if that is not where its last clip does.
    pub end: Option<f64>,
    /// The most seconds to wait for echoes to fade after the end.
    pub tail: f64,
    /// What is quieter than this counts as silence at the end.
    pub floor: f32,
    /// Also keep each of these mixer tracks on its own.
    pub stems: Vec<Id>,
}

impl Default for Request {
    fn default() -> Self {
        Self { rate: 48000, range: None, end: None, tail: 10.0, floor: 1e-4, stems: vec![] }
    }
}

pub type Stereo = [Vec<f32>; 2];

/// Plays a song once more from somewhere, as if it had been played from its start, and gives away each piece with the
/// sample at which it begins. That is a little after `from` at most. Goes on until `each` says false, or all is over.
/// Returns what could not be loaded, and whether it was over.
pub fn again(project: &Project, host: Box<dyn Host>, rate: u32, from: i64, mut each: impl FnMut(i64, [&[f32]; 2]) -> bool) -> (Vec<String>, bool) {
    let mut p = project.clone();
    p.loop_range = None;
    let mut builder = Builder::new(rate, host, true);
    let mut mixer = Mixer::new(rate);
    mixer.stop_at_end = false;
    let plan = builder.plan(&p);
    let (late, body) = (plan.latency as i64, (p.clock().seconds(p.end()) * rate as f64).round() as i64);
    mixer.swap(plan);
    // The whole song is played in blocks that begin behind the delay, so these must lie the same way.
    let from = if from <= late { 0 } else { late + (from - late) / BLOCK as i64 * BLOCK as i64 };
    mixer.drift(from as usize);
    mixer.seek(from);
    mixer.play();
    crate::fast_floats();
    let (mut silent, mut over) = (0, false);
    while !over {
        let at = mixer.position() - late;
        let n = if from == 0 && at < 0 { (-at).min(BLOCK as i64) as usize } else { BLOCK };
        mixer.block(n);
        if at < from { continue }
        let Some(b) = mixer.track(kanade_core::MASTER) else { break };
        let peak = b.iter().flat_map(|x| &x[..n]).fold(0f32, |a, x| a.max(x.abs()));
        silent = if peak < 3e-6 { silent + n as i64 } else { 0 };
        if !each(at, [&b[0][..n], &b[1][..n]]) { return (std::mem::take(&mut builder.problems), false) }
        over = at > body && silent > rate as i64 * 2 || at > body + rate as i64 * 30;
    }
    (std::mem::take(&mut builder.problems), true)
}

pub struct Rendered {
    pub rate: u32,
    pub sound: Stereo,
    pub stems: Vec<(Id, Stereo)>,
    /// Things that could not be loaded.
    pub problems: Vec<String>,
}

/// Plays the song into memory. `progress` gets 0 to 1 and may return false to stop.
pub fn render(project: &Project, host: Box<dyn Host>, request: &Request, progress: impl FnMut(f32) -> bool) -> Result<Rendered> {
    render_on(project, host, request, || 1, progress)
}

/// The same on several processor cores. `cores` is asked again and again how many may be used now.
pub fn render_on(project: &Project, host: Box<dyn Host>, request: &Request, mut cores: impl FnMut() -> usize, mut progress: impl FnMut(f32) -> bool) -> Result<Rendered> {
    let mut p = project.clone();
    p.loop_range = None;
    let clock = p.clock();
    let (from, to) = request.range.unwrap_or((0.0, request.end.unwrap_or(p.end())));
    if !(to > from) {
        return fail("There is nothing to export: the song has no clips");
    }
    let rate = request.rate as f64;
    let mut builder = Builder::new(request.rate, host, true);
    let mut mixer = Mixer::new(request.rate);
    mixer.stop_at_end = false;
    let plan = builder.plan(&p);
    let latency = plan.latency;
    mixer.swap(plan);
    let first = (clock.seconds(from) * rate).round() as i64;
    mixer.drift(first as usize);
    mixer.seek(first);
    mixer.play();
    crate::fast_floats();

    let body = ((clock.seconds(to) - clock.seconds(from)) * rate).round() as usize;
    let most = body + (request.tail.max(0.0) * rate) as usize;
    // Echoes may be far apart, so silence has to last. Only a little of it is kept.
    let (patience, quiet) = ((rate * 2.0) as usize, (rate * 0.4) as usize);
    let mut sound: Stereo = [vec![], vec![]];
    let mut stems: Vec<(Id, Stereo)> = request.stems.iter().map(|id| (*id, [vec![], vec![]])).collect();
    let (mut done, mut silent) = (0usize, 0usize);
    // Delays inside the song make it late as a whole; that much is cut from the front.
    let mut skip = latency;
    let mut round = 0usize;
    while done < most {
        if round % 32 == 0 { mixer.set_cores(cores(), false) }
        round += 1;
        let n = if skip > 0 { skip.min(BLOCK) } else { (most - done).min(BLOCK) };
        mixer.block(n);
        if skip > 0 {
            skip -= n;
            continue;
        }
        let mut peak = 0f32;
        if let Some(b) = mixer.track(kanade_core::MASTER) {
            for side in 0..2 {
                sound[side].extend_from_slice(&b[side][..n]);
                peak = b[side][..n].iter().fold(peak, |a, x| a.max(x.abs()));
            }
        }
        for (id, s) in &mut stems {
            for side in 0..2 {
                match mixer.track(*id) {
                    Some(b) => s[side].extend_from_slice(&b[side][..n]),
                    None => s[side].resize(done + n, 0.0),
                }
            }
        }
        done += n;
        silent = if peak < request.floor { silent + n } else { 0 };
        if done > body && silent > patience {
            let end = (done - silent + quiet).max(body);
            sound.iter_mut().chain(stems.iter_mut().flat_map(|s| &mut s.1)).for_each(|x| x.truncate(end));
            break;
        }
        // The song ends where asked when only a part of it is wanted.
        if done >= body && request.range.is_some() {
            mixer.finish();
        }
        if !progress(done as f32 / most as f32) {
            return fail("Export was stopped");
        }
    }
    Ok(Rendered { rate: request.rate, sound, stems, problems: std::mem::take(&mut builder.problems) })
}
