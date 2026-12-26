//! Loads a VST2 plugin, plays a note, saves and restores its settings, and opens its window for a moment.
//! `probe plugin.dll [--give settings-file] [--keep settings-file] [--window seconds] [--at-once] [--offline]`
use kanade_vst2::*;
#[cfg(windows)]
use std::time::Duration;
use std::time::Instant;

const RATE: f32 = 48000.0;

fn play(p: &mut Processor, seconds: f32) -> Vec<f32> {
    let mut t = Transport { playing: true, tempo: 140.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
    let (blocks, mut all) = ((seconds * RATE / 512.0) as usize, Vec::new());
    for block in 0..blocks {
        if block == 2 { p.note_on(0, 60, 0.8, 1) }
        if block == blocks / 2 { p.note_off(0, 60, 1) }
        let (mut l, mut r) = (vec![0.0; 512], vec![0.0; 512]);
        assert!(p.process(&mut l, &mut r, &t), "process failed");
        all.extend(l);
        t.sample += 512;
        t.beat += 512.0 / RATE as f64 * 140.0 / 60.0;
    }
    all
}

fn say(t: Instant, what: &str, x: &[f32]) {
    let peak = x.iter().fold(0f32, |a, b| a.max(b.abs()));
    let z = x[x.len() / 8..x.len() / 2].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
    println!("{:5.2}s {what}: peak {peak:.3}, crosses zero {:.0} times a second", t.elapsed().as_secs_f32(), z as f32 * RATE / (x.len() * 3 / 8) as f32);
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let option = |name: &str| args.iter().position(|a| a == name).map(|i| args[i + 1].clone());
    #[cfg(windows)]
    kanade_vst3::editor::prepare_thread();
    let t = Instant::now();
    let module = Module::load(args[1].as_ref())?;
    let mut plugin = Plugin::new(&module, 0)?;
    println!("{:5.2}s {:?}", t.elapsed().as_secs_f32(), plugin.info);
    let mut processor = plugin.activate(RATE as f64, 512, args.iter().any(|a| a == "--offline"))?;
    println!("{:5.2}s ready, latency {}, {} parameters", t.elapsed().as_secs_f32(), plugin.latency(), plugin.params().len());
    if !args.iter().any(|a| a == "--at-once") { say(t, "first sound", &play(&mut processor, 1.5)) }
    if let Some(f) = option("--give") {
        if args.iter().any(|a| a == "--at-once") { println!("{:5.2}s own settings: {} bytes", t.elapsed().as_secs_f32(), plugin.state().component.len()) }
        plugin.set_state(&PluginState { component: std::fs::read(f).unwrap(), controller: vec![] })?;
        println!("{:5.2}s settings given", t.elapsed().as_secs_f32());
        #[cfg(windows)]
        kanade_vst3::editor::pump();
        play(&mut processor, 0.5);
        say(t, "sound with them", &play(&mut processor, 3.0));
    }
    let state = plugin.state();
    println!("{:5.2}s settings: {} bytes", t.elapsed().as_secs_f32(), state.component.len());
    if let Some(f) = option("--keep") { std::fs::write(f, &state.component).unwrap() }
    #[cfg(windows)]
    if let Some(s) = option("--window") {
        use kanade_vst3::editor::*;
        let editor = Editor::open(Box::new(plugin.view().expect("a window")), &plugin.info.name, 0)?;
        println!("{:5.2}s window open {:?} handle {}", t.elapsed().as_secs_f32(), editor.size(), editor.window());
        let end = Instant::now() + Duration::from_secs(s.parse().unwrap());
        let still = Transport { playing: false, tempo: 140.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
        while Instant::now() < end && pump() && !editor.is_closed() {
            processor.process(&mut [0.0; 256], &mut [0.0; 256], &still);
            editor.idle();
            std::thread::sleep(Duration::from_millis(8));
        }
        println!("{:5.2}s size at the end {:?}", t.elapsed().as_secs_f32(), editor.size());
    }
    drop(processor);
    drop(plugin);
    println!("{:5.2}s closed cleanly", t.elapsed().as_secs_f32());
    Ok(())
}
