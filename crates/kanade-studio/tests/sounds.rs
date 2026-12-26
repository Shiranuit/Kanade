//! What single sounds are like, and whether they are in tune, through the tools.

mod common;
use common::*;
use kanade_core::{Instrument, SongId};
use kanade_studio::serve;
use kanade_studio::timbre::study;
use serde_json::json;
use std::f32::consts::TAU;

const RATE: u32 = 48000;

/// Two seconds held and one more to ring, from a formula over the seconds and the turn of a wave at `hz` with vibrato.
fn made(hz: f32, cents: f32, speed: f32, f: impl Fn(f32, f32) -> f32) -> Vec<f32> {
    let mut turn = 0f32;
    (0..RATE as usize * 3).map(|i| {
        let t = i as f32 / RATE as f32;
        turn += hz * 2f32.powf(cents / 1200.0 * (t * speed * TAU).sin()) / RATE as f32;
        f(t, turn.fract() * TAU) * 0.3
    }).collect()
}

fn gate(t: f32, attack: f32, release: f32) -> f32 {
    (t / attack).min(1.0) * if t > 2.0 { (-(t - 2.0) * 6.9 / release).exp() } else { 1.0 }
}

fn noise() -> impl Fn() -> f32 {
    let s = std::cell::Cell::new(1u32);
    move || { s.set(s.get().wrapping_mul(1_664_525).wrapping_add(1_013_904_223)); s.get() as i32 as f32 / i32::MAX as f32 }
}

#[test]
fn it_says_what_a_listener_would_notice() {
    let says = |x: &[f32]| study(x, RATE, Some(2.0), None).unwrap();
    let words = |s: &kanade_studio::timbre::Sound| s.traits().iter().map(kanade_studio::timbre::said).collect::<Vec<_>>().join("\n");
    let rich = |a: f32| (1..12).map(|h| (a * h as f32).sin() / h as f32).sum::<f32>();

    // The mistake this was made for.
    let saw = says(&made(587.33, 30.0, 5.5, |t, a| a.sin() * gate(t, 0.05, 0.2)));
    let w = saw.waver.unwrap();
    assert!((w.much - 30.0).abs() < 3.0 && (w.speed - 5.5).abs() < 0.15, "{w:?}");
    assert!((saw.note.unwrap() - 74.0).abs() < 0.05, "{:?}", saw.note);
    assert!(words(&saw).starts_with("a pure tone that wavers: close to a musical saw ("), "{}", words(&saw));

    let still = says(&made(440.0, 0.0, 1.0, |t, a| rich(a) * gate(t, 0.2, 0.2)));
    assert!(still.waver.is_none() && still.throb.is_none(), "{still:?}");
    assert!(still.tone > 0.99 && (0.07..0.15).contains(&still.attack), "{still:?}");
    assert!(["a clean tone", "swells in (", "holds"].iter().all(|t| words(&still).contains(t)), "{}", words(&still));

    let n = noise();
    let air = says(&made(440.0, 0.0, 1.0, |t, _| n() * gate(t, 0.05, 0.1)));
    assert!(air.note.is_none() && words(&air).contains("no clear note"), "{air:?}");
    let breathy = says(&made(440.0, 0.0, 1.0, |t, a| (rich(a) + n() * 0.35) * gate(t, 0.05, 0.1)));
    assert!(breathy.note.is_some() && (0.8..0.99).contains(&breathy.tone), "{breathy:?}");

    let plucked = says(&made(220.0, 0.0, 1.0, |t, a| rich(a) * (-t * 3.5).exp()));
    assert!(plucked.sunk > 25.0 && plucked.attack < 0.03, "{plucked:?}");
    assert!(plucked.waver.is_none() && plucked.throb.is_none(), "{plucked:?}");

    let hollow = says(&made(220.0, 0.0, 1.0, |t, a| [1.0f32, 3.0, 5.0, 7.0].iter().map(|h| (a * h).sin() / h).sum::<f32>() * gate(t, 0.02, 0.1)));
    assert!(words(&hollow).contains("hollow"), "{}", words(&hollow));
    let throbs = says(&made(330.0, 0.0, 1.0, |t, a| rich(a) * gate(t, 0.02, 0.1) * 10f32.powf(4.0 * (t * 4.0 * TAU).sin() / 20.0)));
    assert!(throbs.throb.is_some_and(|x| (x.much - 4.0).abs() < 0.6 && (x.speed - 4.0).abs() < 0.15) && throbs.waver.is_none(), "{throbs:?}");
    assert!(study(&vec![0.0; 9000], RATE, None, None).is_none());
}

#[test]
fn instruments_are_heard_and_put_in_tune() {
    let (channel, dir, studio) = setup("sounds");
    serve::start(studio.clone(), channel.clone()).unwrap();
    let mut a = Agent::new(&channel, "Ears");
    let s = song(&mut a, json!({"name": "Ears"}));
    let write = |folder: &str, name: &str, key: f32| {
        std::fs::create_dir_all(dir.join(folder)).unwrap();
        let x = made(440.0 * 2f32.powf((key - 69.0) / 12.0), 0.0, 1.0, |_, a| a.sin() + (2.0 * a).sin() * 0.5 + (3.0 * a).sin() * 0.3);
        kanade_export::write(&dir.join(folder).join(name), &[x.clone(), x], RATE, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    };
    // Names one octave too low, which is found while loading.
    for (n, k) in [("X_C3.wav", 60.0), ("X_G3.wav", 67.0), ("X_C4.wav", 72.0), ("X_G4.wav", 79.0)] { write("low", n, k) }
    let t = a.ok("track_add", json!({"song": s, "name": "Low", "kind": "sampler", "path": dir.join("low")}));
    assert!(t.contains("an octave higher than their names say"), "{t}");
    let t = a.ok("sound_try", json!({"song": s, "track": "Low", "notes": ["C4", "A4"], "seconds": 1}));
    assert!(t.contains("In tune: C4, A4"), "{t}");
    // Told so by the user: taken as it is.
    a.ok("track_change", json!({"song": s, "track": "Low", "sound": {"kind": "sampler", "path": dir.join("low"), "octaves": 0}}));
    let t = a.ok("sound_try", json!({"song": s, "track": "Low", "notes": ["C4"], "seconds": 1}));
    assert!(t.contains("OUT OF TUNE: C4 is an octave too high"), "{t}");
    let t = a.ok("sound_try", json!({"song": s, "track": "Low", "notes": ["C4"], "seconds": 1, "tune": true}));
    assert!(t.contains("all recordings moved by 1 octave") && t.contains("In tune: C4"), "{t}");
    // Small faults, and one recording that is something else.
    for (n, k) in [("Y_C4.wav", 60.2), ("Y_E4.wav", 63.7), ("Y_G4.wav", 67.0), ("Y_C5.wav", 69.0), ("Y_E5.wav", 76.0), ("Y_G5.wav", 79.0)] { write("fine", n, k) }
    a.ok("track_add", json!({"song": s, "name": "Fine", "kind": "sampler", "path": dir.join("fine")}));
    let t = a.ok("sound_try", json!({"song": s, "track": "Fine", "notes": ["C4", "E4"], "seconds": 1, "tune": true}));
    assert!(t.contains("2 of 6 recordings tuned, by up to 3") && t.contains("Y_C5 sounds like A4, though it should be C5"), "{t}");
    assert!(t.contains("In tune: C4, E4"), "{t}");
    let p = studio.song(s as SongId).unwrap().project();
    let Some(Instrument::Sampler { zones, .. }) = p.tracks.iter().find(|t| t.name == "Fine").unwrap().instrument().map(|i| &**i) else { panic!() };
    assert!((zones[0].root - 60.2).abs() < 0.03 && zones[3].root == 72.0, "{zones:?}");
    // Loud and soft recordings that nobody meant to differ.
    for (i, (n, k)) in [("Z_C4.wav", 60.0), ("Z_E4.wav", 64.0), ("Z_G4.wav", 67.0), ("Z_C5.wav", 72.0)].into_iter().enumerate() {
        let x = made(440.0 * 2f32.powf((k - 69.0) / 12.0), 0.0, 1.0, |_, a| a.sin() * if i == 1 { 0.1 } else { 1.0 });
        std::fs::create_dir_all(dir.join("uneven")).unwrap();
        kanade_export::write(&dir.join("uneven").join(n), &[x.clone(), x], RATE, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    }
    a.ok("track_add", json!({"song": s, "name": "Uneven", "kind": "sampler", "path": dir.join("uneven")}));
    let t = a.ok("sound_try", json!({"song": s, "track": "Uneven", "notes": ["C4", "E4"], "seconds": 1}));
    assert!(t.contains("UNEVEN: E4 is 20 dB softer than C4"), "{t}");
    let t = a.ok("sound_try", json!({"song": s, "track": "Uneven", "notes": ["C4", "E4"], "seconds": 1, "even": true}));
    assert!(t.contains("1 of 4 recordings evened out, by up to 20 dB") && !t.contains("UNEVEN"), "{t}");
    // A recording that swells for a second speaks at once afterwards.
    std::fs::create_dir_all(dir.join("late")).unwrap();
    let x = made(440.0, 0.0, 1.0, |t, a| a.sin() * (t / 1.5).min(1.0).powi(2));
    kanade_export::write(&dir.join("late/L_A4.wav"), &[x.clone(), x], RATE, kanade_export::Format::Wav { bits: 24 }, false).unwrap();
    a.ok("track_add", json!({"song": s, "name": "Late", "kind": "sampler", "path": dir.join("late")}));
    let t = a.ok("sound_try", json!({"song": s, "track": "Late", "notes": ["A4"]}));
    assert!(t.contains("swells in slowly"), "{t}");
    let t = a.ok("sound_try", json!({"song": s, "track": "Late", "notes": ["A4"], "prompt": true}));
    assert!(t.contains("1 of 1 recordings begin sooner, by up to 0.8 s") && !t.contains("swells in slowly"), "{t}");
    // Files, and what cannot be done.
    assert!(a.ok("sound_try", json!({"path": dir.join("fine/Y_G4.wav")})).contains("Sounds like G4"));
    assert!(a.no("sound_try", json!({"song": s})).contains("Give `song` and `track`"));
    a.ok("track_add", json!({"song": s, "name": "Synth", "kind": "synth"}));
    assert!(a.no("sound_try", json!({"song": s, "track": "Synth", "tune": true})).contains("Only instruments made of recordings"));
    assert!(a.ok("sound_try", json!({"song": s, "track": "Synth"})).contains("In tune: C3, C4, C5"));
    // Beside a recording: what differs, and what would help.
    let t = a.ok("sound_try", json!({"song": s, "track": "Synth", "beside": dir.join("fine/Y_G4.wav"), "inside": true}));
    assert!(t.contains("G4 beside the recording") && t.contains("Try: ") && t.matches("Overtones 1 to").count() == 2, "{t}");
    assert!(a.ok("sound_try", json!({"path": dir.join("fine/Y_G4.wav"), "inside": true})).contains("Noise beside each"));
}

/// From the lowest strings to the top of a flute, with strong and weak lowest tones.
#[test]
fn notes_are_recognised_from_low_to_high() {
    let shapes: [(&str, fn(f32) -> f32); 5] = [
        ("pure", |a| a.sin()),
        ("rich", |a| (1..9).map(|h| (a * h as f32).sin() / h as f32).sum::<f32>()),
        ("strong second", |a| 0.5 * a.sin() + (2.0 * a).sin()),
        ("weak lowest", |a| 0.12 * a.sin() + (2.0 * a).sin() + 0.12 * (3.0 * a).sin()),
        ("hollow", |a| a.sin() + (3.0 * a).sin() / 3.0),
    ];
    for key in (28..=106).step_by(3) {
        for (name, f) in &shapes {
            // So high, no instrument has overtones that strong.
            let hz = 440.0 * 2f32.powf((key as f32 + 0.3 - 69.0) / 12.0);
            if *name != "pure" && hz > 2400.0 { continue }
            let x = made(hz, 0.0, 1.0, |_, a| f(a));
            let n = kanade_studio::mapping::note_heard(&x, RATE as f32);
            assert!(n.is_some_and(|n| (n - key as f32 - 0.3).abs() < 0.04), "{name} {}: {n:?}", key as f32 + 0.3);
        }
    }
}
