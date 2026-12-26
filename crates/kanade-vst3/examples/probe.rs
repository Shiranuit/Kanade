//! Loads a plugin, plays a note, saves and restores its state, and opens its window for a moment.
//! `probe plugin.vst3 [component-state-file] [--window seconds]`
use kanade_vst3::*;
#[cfg(windows)]
use std::time::Duration;
use std::time::Instant;

fn play(p: &mut Processor) -> (f32, Vec<f32>) {
    let mut t = Transport { playing: true, tempo: 140.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
    let (mut peak, mut all) = (0f32, Vec::new());
    for block in 0..260 {
        if block == 2 {
            p.note_on(0, 62, 0.8, 1);
        }
        if block == 130 {
            p.note_off(0, 62, 1);
        }
        let (mut l, mut r) = (vec![0.0; 512], vec![0.0; 512]);
        assert!(p.process(&mut l, &mut r, &t), "process failed");
        peak = l.iter().chain(&r).fold(peak, |a, b| a.max(b.abs()));
        all.extend(l);
        t.sample += 512;
        t.beat += 512.0 / 44100.0 * 140.0 / 60.0;
    }
    (peak, all)
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    #[cfg(windows)]
    editor::prepare_thread();
    let t = Instant::now();
    let module = Module::load(args[1].as_ref())?;
    let classes = module.classes();
    println!("{:5.2}s file open: {classes:?}", t.elapsed().as_secs_f32());
    let mut plugin = Plugin::new(&module, &classes[0])?;
    println!("{:5.2}s created", t.elapsed().as_secs_f32());
    let mut processor = plugin.activate(44100.0, 512, false)?;
    println!("{:5.2}s ready, latency {}, {} parameters, pitch bend {:?}", t.elapsed().as_secs_f32(), processor.latency, plugin.params().len(), plugin.midi_controller(129));
    println!("{:5.2}s default sound peak {:.3}", t.elapsed().as_secs_f32(), play(&mut processor).0);
    let state = plugin.state();
    plugin.set_state(&state)?;
    println!("{:5.2}s state {} + {} bytes, restored", t.elapsed().as_secs_f32(), state.component.len(), state.controller.len());
    if let Some(file) = args.get(2).filter(|a| !a.starts_with("--")) {
        plugin.set_state(&PluginState { component: std::fs::read(file).unwrap(), controller: vec![] })?;
        play(&mut processor);
        let (peak, audio) = play(&mut processor);
        println!("{:5.2}s given sound peak {peak:.3}", t.elapsed().as_secs_f32());
        let z = audio[8000..].windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        println!("       rough pitch {:.0} Hz", z as f32 * 44100.0 / (audio.len() - 8000) as f32);
    }
    #[cfg(windows)]
    if let Some(i) = args.iter().position(|a| a == "--window") {
        let seconds: u64 = args[i + 1].parse().unwrap();
        let editor = editor::Editor::open(plugin.face()?, &plugin.info.name, 0)?;
        println!("{:5.2}s window open {:?} handle {}", t.elapsed().as_secs_f32(), editor.size(), editor.window());
        let end = Instant::now() + Duration::from_secs(seconds);
        while Instant::now() < end && editor::pump() && !editor.is_closed() {
            play_silence(&mut processor);
            std::thread::sleep(Duration::from_millis(8));
        }
    }
    drop(processor);
    drop(plugin);
    println!("{:5.2}s closed cleanly", t.elapsed().as_secs_f32());
    Ok(())
}

#[cfg(windows)]
fn play_silence(p: &mut Processor) {
    let t = Transport { playing: false, tempo: 140.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
    p.process(&mut [0.0; 256], &mut [0.0; 256], &t);
}
