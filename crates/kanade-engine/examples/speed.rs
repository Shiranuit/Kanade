//! Time each built-in instrument and effect needs, as a share of real time at 48 kHz.
use kanade_core::*;
use kanade_engine::*;
use std::sync::Arc;
use std::time::Instant;

fn main() {
    fast_floats();
    let c = Context { rate: 48000.0, playing: true, bpm: 120.0, beat: 0.0, sample: 0, beats_per_bar: 4 };
    let noise: Vec<f32> = (0..BLOCK as u32).map(|i| (i.wrapping_mul(2654435761) as i32 as f32 / i32::MAX as f32) * 0.5).collect();
    let time = |name: &str, u: &mut dyn Unit| {
        let blocks = 1500;
        let t = Instant::now();
        for _ in 0..blocks {
            let (mut l, mut r) = ([0.0; BLOCK], [0.0; BLOCK]);
            l.copy_from_slice(&noise);
            r.copy_from_slice(&noise);
            u.process(&mut l, &mut r, &c);
            std::hint::black_box((&l, &r));
        }
        println!("{name:<12} {:.2} %", t.elapsed().as_secs_f64() / (blocks as f64 * BLOCK as f64 / 48000.0) * 100.0);
    };
    let mut s = instruments::SynthUnit::new(&Synth::default(), 48000.0);
    for i in 0..4 { s.event(0, Event::On { pitch: 50 + i * 4, velocity: 0.8, id: i as u32, bends: false }); }
    time("synth x4", &mut s);
    let sound: Arc<[f32]> = (0..48000 * 20).map(|i| (i as f32 * 0.05).sin()).collect();
    let sample = Arc::new(Sample { rate: 48000, left: sound.clone(), right: sound });
    let mut s = instruments::SamplerUnit::new(Arc::new(instruments::SamplerData { zones: vec![(Zone::default(), sample)], envelope: Envelope::default() }), 48000.0);
    for i in 0..4 { s.event(0, Event::On { pitch: 57 + i, velocity: 0.8, id: i as u32, bends: false }); }
    time("sampler x4", &mut s);
    for k in ["eq", "compressor", "limiter", "reverb", "delay", "saturator", "chorus", "stereo"] {
        time(k, &mut *effects::build(&Arc::new(EffectKind::preset(k).unwrap()), 48000.0).unwrap());
    }
}
