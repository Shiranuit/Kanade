#![cfg(windows)]
//! VST2 plugins, by way of a small one made for this.
use kanade_core::*;
use kanade_engine::*;
use kanade_plugins::Plugins;
use kanade_vst2::{Module, Plugin, Transport, WHEEL, scan};
use std::path::PathBuf;

fn tiny() -> PathBuf {
    let me = std::env::current_exe().unwrap();
    me.ancestors().map(|a| a.join("examples/tiny_vst2.dll")).find(|p| p.is_file()).expect("it is built together with all tests of this package")
}

fn loud(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn hz(x: &[f32], rate: f32) -> f32 {
    x.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count() as f32 * rate / x.len() as f32
}

#[test]
fn a_file_tells_what_it_is_without_being_loaded() {
    assert_eq!(scan::look(&tiny()), scan::Kind::Works);
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    assert_eq!(scan::look(&system.join("System32/kernel32.dll")), scan::Kind::No);
    assert!(!scan::offered(&system.join("SysWOW64/kernel32.dll")).is_some_and(|x| x.0), "a 32-bit library is told apart");
    assert_eq!(scan::look(&system), scan::Kind::No);
    let e = Module::load(&system.join("System32/kernel32.dll")).err().unwrap().0;
    assert!(e.contains("not a VST2 plugin"), "{e}");
    assert!(scan::find(tiny().parent().unwrap()).contains(&tiny()));
}

#[test]
fn it_plays_bends_and_remembers() {
    let module = Module::load(&tiny()).unwrap();
    // A file with several plugins gives its first one.
    let mut p = Plugin::new(&module, 0).unwrap();
    assert_eq!((p.info.name.as_str(), p.info.vendor.as_str(), p.info.instrument, p.info.id), ("Tiny", "Kanade tests", true, 0x54696e79));
    assert!(Plugin::new(&module, 5).is_err());
    let mut s = p.activate(48000.0, 512, false).unwrap();
    assert_eq!(p.latency(), 32);
    let mut beat = 0.0;
    let mut play = |s: &mut kanade_vst2::Processor, blocks: usize| {
        let mut all = vec![];
        for _ in 0..blocks {
            let (mut l, mut r) = ([0.0; 512], [0.0; 512]);
            assert!(s.process(&mut l, &mut r, &Transport { playing: true, tempo: 120.0, beat, sample: 0, beats_per_bar: 4 }));
            assert_eq!(l, r);
            beat += 0.02;
            all.extend(l);
        }
        all
    };
    s.note_on(0, 69, 1.0, 1);
    let x = play(&mut s, 60);
    assert!((hz(&x, 48000.0) - 440.0).abs() < 4.0 && (loud(&x) - 0.354).abs() < 0.01, "{} {}", hz(&x, 48000.0), loud(&x));
    // The wheel all the way up is two semitones here, and the middle is the note itself.
    s.set_param(0, WHEEL, 1.0);
    assert!((hz(&play(&mut s, 60), 48000.0) - 493.9).abs() < 4.0);
    s.set_param(0, WHEEL, 0.5);
    assert!((hz(&play(&mut s, 60), 48000.0) - 440.0).abs() < 4.0);
    // The same key again before the first note has ended: the late end of the first must not end the second.
    s.note_on(0, 69, 1.0, 2);
    s.note_off(0, 69, 1);
    assert!(loud(&play(&mut s, 4)) > 0.3);
    s.note_off(0, 69, 2);
    assert_eq!(loud(&play(&mut s, 4)), 0.0);

    let knobs = p.params();
    assert_eq!((knobs.len(), knobs[0].name.as_str(), knobs[0].units.as_str()), (1, "Level", "%"));
    p.feedback();
    p.set_param(0, 0.25);
    assert_eq!(p.param(0), Some((0.25, "25".into())));
    assert!(p.feedback().edits.is_empty(), "what we turned ourselves is no news");
    let kept = p.state();
    p.set_param(0, 1.0);
    p.set_state(&kept).unwrap();
    assert_eq!(p.param(0).unwrap().0, 0.25);
    assert!(p.set_state(&kanade_vst2::PluginState { component: b"something else".to_vec(), controller: vec![] }).is_err());
    assert!(p.param(1).is_none() && p.view().is_none());
}

#[test]
fn it_runs_in_a_process_of_its_own_like_any_plugin() {
    let mut p = Project::default();
    let t = p.add_instrument("Tiny", Instrument::Plugin(PluginRef::new(tiny(), "", "Tiny")));
    let q = p.add_pattern("P", 4.0);
    p.pattern_mut(q).unwrap().notes = notation::melody("A4:4", 0.0, 30).unwrap().0;
    p.add_clip(t, 0.0, 4.0, Content::Pattern { pattern: q }).unwrap();
    unsafe { std::env::set_var("KANADE_PLUGIN", env!("CARGO_BIN_EXE_kanade-plugin")) };
    let plugins = Plugins::default();
    let mut b = Builder::new(48000, Box::new(plugins.clone()), false);
    let mut m = Mixer::new(48000);
    m.swap(b.plan(&p));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let r = plugins.get(t).unwrap();
    assert_eq!((r.info.name.as_str(), r.info.class.as_str(), r.info.instrument, r.info.latency), ("Tiny", "54696e79", true, 32));
    assert_eq!(r.set(0, 0.25).unwrap(), "25");
    let kept = r.changed_state().unwrap().expect("its settings are new to the song");
    file::set_plugin_state(&mut p, t, kept);
    // An export starts another copy, which has to sound as it was set.
    let heard = |p: &Project| {
        let made = render(p, Box::new(Plugins::default()), &Request { tail: 0.5, ..Default::default() }, |_| true).unwrap();
        assert!(made.problems.is_empty(), "{:?}", made.problems);
        made.sound[0][4800..48000].to_vec()
    };
    let x = heard(&p);
    assert!((hz(&x, 48000.0) - 440.0).abs() < 4.0, "{}", hz(&x, 48000.0));
    file::set_plugin_state(&mut p, t, Default::default());
    let y = heard(&p);
    assert!((loud(&y) / loud(&x) - 2.0).abs() < 0.05, "{} {}", loud(&y), loud(&x));
}
