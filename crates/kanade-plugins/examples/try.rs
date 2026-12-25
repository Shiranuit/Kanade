//! `try plugin.vst3 [--effect]`: plays a plugin through the engine, saves and restores it, then stops it by force.
use kanade_core::*;
use kanade_engine::*;
use kanade_plugins::Plugins;
use std::time::Instant;

fn rms(x: &[f32]) -> f32 { (x.iter().map(|x| x * x).sum::<f32>() / x.len().max(1) as f32).sqrt() }

fn main() -> Result<()> {
    let path = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let effect = std::env::args().nth(2).is_some_and(|a| a == "--effect");
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    let r = PluginRef { path, class: String::new(), name: name.clone(), state: Default::default() };
    let mut p = Project::default();
    let c = p.add_channel("X", if effect { Instrument::Synth(Synth::default()) } else { Instrument::Plugin(r.clone()) });
    let out = p.channels[0].output;
    let owner = if effect { p.add_effect(out, EffectKind::Plugin(r), None)? } else { c };
    let q = p.add_pattern("P", 8.0);
    p.pattern_mut(q)?.notes = notation::melody("D3:2 A3 D4 F4", c, 0.0, 100)?.0;
    let t = p.add_track("T");
    p.add_clip(t, 0.0, 8.0, Content::Pattern { pattern: q })?;

    let plugins = Plugins::default();
    let clock = Instant::now();
    let mut b = Builder::new(48000, Box::new(plugins.clone()), false);
    let mut m = Mixer::new(48000);
    m.swap(b.plan(&p));
    println!("{name}: opened in {:.2} s, problems {:?}", clock.elapsed().as_secs_f32(), b.problems);
    let Some(remote) = plugins.get(owner) else { return Ok(()) };
    println!("  {:?}", remote.info);
    m.play();
    let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
    let (mut worst, mut total, mut all) = (0f32, 0f32, vec![]);
    for _ in 0..760 {
        let t = Instant::now();
        m.process(&mut l, &mut r);
        let ms = t.elapsed().as_secs_f32() * 1000.0;
        worst = worst.max(ms);
        total += ms;
        all.extend_from_slice(&l);
    }
    println!("  live: {:.3} ms a block on average, {worst:.2} at worst (one lasts 5.33); loudness each second {:?}", total / 760.0, all.chunks(48000).map(|c| (rms(c) * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    let state = remote.changed_state()?;
    println!("  settings: {:?} bytes, {} parameters", state.as_ref().map(|s| (s.component.len(), s.controller.len())), remote.params()?.len());
    if let Some(s) = state { file::set_plugin_state(&mut p, owner, s); }
    let clock = Instant::now();
    let made = render(&p, Box::new(Plugins::default()), &Request { tail: 1.0, ..Default::default() }, |_| true)?;
    println!("  export in its own process: {:.2} s, problems {:?}, loudness each second {:?}", clock.elapsed().as_secs_f32(), made.problems, made.sound[0].chunks(48000).map(|c| (rms(c) * 1000.0).round() / 1000.0).collect::<Vec<_>>());
    m.seek(0);
    m.play();
    for i in 0..200 {
        if i == 50 { remote.stop_by_force(); }
        let t = Instant::now();
        m.process(&mut l, &mut r);
        if t.elapsed().as_millis() > 20 { println!("  block {i} took {:?}", t.elapsed()); }
    }
    println!("  after the crash: alive {}, sound {:.3}, asking it says: {:?}", remote.is_alive(), rms(&l), remote.params().err().map(|e| e.0));
    b.reopen(owner);
    drop(remote);
    m.swap(b.plan(&p));
    println!("  reopened: alive {}", plugins.get(owner).is_some_and(|r| r.is_alive()));
    Ok(())
}
