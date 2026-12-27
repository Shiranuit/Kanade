use kanade_engine::Sample;
use kanade_export::*;

fn tone(rate: u32) -> [Vec<f32>; 2] {
    [440.0f64, 660.0].map(|hz| (0..rate * 2).map(|i| ((i as f64 * hz * std::f64::consts::TAU / rate as f64).sin() * 0.4) as f32).collect())
}
fn level(x: &[f32], hz: f64, rate: u32) -> f64 {
    let (a, b) = x.iter().enumerate().fold((0.0, 0.0), |(a, b), (i, v)| { let w = i as f64 * hz * std::f64::consts::TAU / rate as f64; (a + *v as f64 * w.cos(), b + *v as f64 * w.sin()) });
    2.0 * (a * a + b * b).sqrt() / x.len() as f64
}

#[test]
fn every_format_reads_back_right() {
    let dir = std::env::temp_dir().join(format!("kanade-files-{}", std::process::id()));
    for rate in [44100, 48000] {
        let sound = tone(rate);
        // 16 bits: half a step of rounding, and up to one step of the noise that hides it.
        for (name, bits, exact) in [("a.wav", Some(16), 1.5 / 32768.0 + 1e-7), ("b.wav", None, 3e-7), ("c.wav", Some(32), 0.0), ("d.flac", Some(16), 1.5 / 32768.0 + 1e-7), ("e.flac", None, 3e-7), ("f.ogg", None, 1.0), ("g.mp3", None, 1.0), ("h.m4a", None, 1.0), ("i.aac", None, 1.0)] {
            let path = dir.join(format!("{rate}-{name}"));
            write(&path, &sound, rate, Format::from_name(&path, bits, None).unwrap(), name == "a.wav").unwrap();
            let back = Sample::read(&path).unwrap();
            assert_eq!(back.rate, rate, "{name}");
            assert!((back.seconds() - 2.0).abs() < 0.08, "{name} lasts {}", back.seconds());
            if exact < 1.0 {
                let worst = back.left.iter().zip(&sound[0]).chain(back.right.iter().zip(&sound[1])).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                assert!(worst <= exact, "{name} differs by {worst}");
            } else {
                let mid = rate as usize / 2..rate as usize * 3 / 2;
                assert!((level(&back.left[mid.clone()], 440.0, rate) - 0.4).abs() < 0.01, "{name} left");
                assert!((level(&back.right[mid.clone()], 660.0, rate) - 0.4).abs() < 0.01, "{name} right");
                assert!(level(&back.left[mid], 660.0, rate) < 0.01, "{name} keeps the sides apart");
                // A bare .aac cannot say what comes before the sound; the others are as long as the song and begin with it.
                if name != "i.aac" {
                    assert!(back.left.len().abs_diff(sound[0].len()) <= 1024, "{name} is {} samples longer", back.left.len() as i64 - sound[0].len() as i64);
                    let off = |by: usize| (rate as usize / 2..rate as usize).map(|i| (back.left[i + by] - sound[0][i]).abs()).fold(0.0, f32::max);
                    assert!(off(0) < 0.05, "{name} begins at another time");
                }
            }
        }
    }
    assert!(Format::from_name("x.xyz".as_ref(), None, None).is_err());
    assert!(Format::from_name("x.flac".as_ref(), Some(32), None).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn loudness_loops_and_pictures() {
    // A 1 kHz tone at -20 dB on both sides measures -20 LUFS (within the filter's tolerance).
    let x: Vec<f32> = (0..48000 * 4).map(|i| (i as f32 * 1000.0 * std::f32::consts::TAU / 48000.0).sin() * 0.1).collect();
    let mut s = [x.clone(), x];
    let m = loudness(&s, 48000).unwrap();
    assert!((m.integrated + 20.0).abs() < 0.2 && (m.true_peak + 20.0).abs() < 0.1, "{m:?}");
    bring_to(&mut s, 48000, -14.0, -1.0).unwrap();
    assert!((loudness(&s, 48000).unwrap().integrated + 14.0).abs() < 0.1);
    let change = bring_to(&mut s, 48000, 0.0, -1.0).unwrap();
    assert!((loudness(&s, 48000).unwrap().true_peak + 1.0).abs() < 0.05, "held at the ceiling, {change}");
    assert!(bring_to(&mut [vec![0.0; 48000], vec![0.0; 48000]], 48000, -14.0, -1.0).is_err());

    let mut f = [vec![1.0, 2.0, 3.0, 0.5, 0.25], vec![0.0; 5]];
    fold(&mut f, 3);
    assert_eq!(f[0], [1.5, 2.25, 3.0]);

    let b = listen::balance(&s, 48000);
    assert!(b[3] > -0.1 && b[1] < -40.0, "{b:?}");
    assert!((listen::sameness(&s) - 1.0).abs() < 1e-4);
    let png = listen::picture(&s, 48000, 400, 240).unwrap();
    assert_eq!(&png[1..4], b"PNG");
}
