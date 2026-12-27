//! Plays a note on every instrument of the installed FL Studio, through Kanade: `fl_studio [part] [of how many]`.
use kanade_core::*;
use kanade_engine::*;
use kanade_plugins::{FL_STUDIO, Plugins, library};

fn main() -> Result<()> {
    let n: Vec<usize> = std::env::args().skip(1).filter_map(|a| a.parse().ok()).collect();
    let (part, of) = (n.first().copied().unwrap_or(0), n.get(1).copied().unwrap_or(1));
    for x in library(&[], true).into_iter().filter(|x| x.group == FL_STUDIO).skip(part).step_by(of) {
        let mut p = Project::default();
        let t = p.add_instrument(&x.name, Instrument::Plugin(x.plugin()));
        let q = p.add_pattern("P", 5.0);
        p.pattern_mut(q)?.notes = notation::melody("r:1 C4:3", 0.0, 100)?.0;
        p.add_clip(t, 0.0, 5.0, Content::Pattern { pattern: q })?;
        let clock = std::time::Instant::now();
        let made = render(&p, Box::new(Plugins::default()), &Request { tail: 0.5, ..Default::default() }, |_| true)?;
        // The note stands at half a second.
        let all = &made.sound[0];
        let peak = all.iter().fold(0f32, |a, x| a.max(x.abs()));
        let begin = all.iter().position(|x| x.abs() > peak * 0.02 && peak > 1e-4).map_or(String::new(), |i| format!("{:+.1} ms", (i as f32 / 48.0) - 500.0));
        let y = &all[28_800..84_000];
        let loud = (y.iter().map(|x| x * x).sum::<f32>() / y.len() as f32).sqrt();
        let note = crossings(y);
        println!("{:24} {:5} sounds  {:.1} s  {}  {note}  {begin:>9}  {:?}", x.name, x.sounds.len(), clock.elapsed().as_secs_f32(), if loud > 1e-5 { format!("{:6.1} dB", 20.0 * loud.log10()) } else { "silent   ".into() }, made.problems);
    }
    Ok(())
}

/// How often it crosses zero, as a rough sign of its pitch.
fn crossings(x: &[f32]) -> String {
    format!("{:5.0} Hz", x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 * 48000.0 / x.len() as f32)
}
