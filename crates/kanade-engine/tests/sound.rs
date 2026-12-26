//! Checks what comes out, not how it is made.

use std::path::PathBuf;
use std::sync::Arc;

use kanade_core::*;
use kanade_engine::*;

const RATE: u32 = 48000;

fn wav(name: &str, rate: u32, data: &[f32]) -> PathBuf {
    let path = std::env::temp_dir().join(format!("kanade-{}-{name}.wav", std::process::id()));
    let bytes: Vec<u8> = data.iter().flat_map(|x| x.to_le_bytes()).collect();
    let mut f = b"RIFF".to_vec();
    f.extend((36 + bytes.len() as u32).to_le_bytes());
    f.extend(b"WAVEfmt \x10\0\0\0\x03\0\x01\0");
    f.extend(rate.to_le_bytes());
    f.extend((rate * 4).to_le_bytes());
    f.extend([4, 0, 32, 0]);
    f.extend(b"data");
    f.extend((bytes.len() as u32).to_le_bytes());
    f.extend(bytes);
    std::fs::write(&path, f).unwrap();
    path
}

fn sine(rate: u32, hz: f32, seconds: f32, level: f32) -> Vec<f32> {
    (0..(rate as f32 * seconds) as usize).map(|i| (i as f64 * hz as f64 * std::f64::consts::TAU / rate as f64).sin() as f32 * level).collect()
}

/// A song with one recording from beat 0 on a track. 60 bpm, so beats are seconds.
fn with_audio(path: PathBuf, beats: f64) -> (Project, Id) {
    let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 60.0 }], ..Default::default() };
    let track = p.add_track("Audio", Source::Recordings);
    p.add_clip(track, 0.0, beats, audio(path, beats)).unwrap();
    (p, track)
}

fn audio(path: PathBuf, seconds: f64) -> Content {
    Content::Audio { path, seconds, gain_db: 0.0, fade_in: 0.0, fade_out: 0.0, semitones: 0.0, reverse: false, effects: vec![] }
}

fn play(p: &Project) -> Rendered {
    let r = render(p, Box::new(NoPlugins), &Request { rate: RATE, ..Default::default() }, |_| true).unwrap();
    assert_eq!(r.problems, Vec::<String>::new());
    r
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |a, b| a.max(b.abs()))
}
fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|x| x * x).sum::<f32>() / x.len() as f32).sqrt()
}
fn level(x: &[f32], hz: f32) -> f32 {
    let (mut a, mut b) = (0f64, 0f64);
    for (i, v) in x.iter().enumerate() {
        let w = i as f64 * hz as f64 * std::f64::consts::TAU / RATE as f64;
        a += *v as f64 * w.cos();
        b += *v as f64 * w.sin();
    }
    (2.0 * (a * a + b * b).sqrt() / x.len() as f64) as f32
}
fn near(a: f32, b: f32, by: f32, what: &str) {
    assert!((a - b).abs() <= by, "{what}: got {a}, expected {b} within {by}");
}

fn synth(spec: Synth, pitch: u8, start: f64, length: f64) -> Project {
    let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 60.0 }], ..Default::default() };
    let c = p.add_instrument("Synth", Instrument::Synth(spec));
    let q = p.add_pattern("P", 4.0);
    p.pattern_mut(q).unwrap().notes.push(Note::new(start, length, pitch, 127));
    p.add_clip(c, 0.0, 4.0, Content::Pattern { pattern: q }).unwrap();
    p
}

fn plain() -> Synth {
    let e = Envelope { attack: 0.0005, decay: 0.1, sustain: 1.0, release: 0.02 };
    Synth { wave: Wave::Sine, blend: 0.0, voices: 1, detune: 0.0, cutoff_hz: 20000.0, resonance: 0.0, filter_octaves: 0.0, filter: e, amp: e, ..Default::default() }
}

#[test]
fn recordings_come_out_untouched_and_on_time() {
    let mut data = sine(RATE, 440.0, 1.0, 0.5);
    data[0] = 0.9;
    let (p, _) = with_audio(wav("same", RATE, &data), 1.0);
    let r = play(&p);
    let worst = (0..RATE as usize - 200).map(|i| (r.sound[0][i] - data[i]).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-6, "differs by {worst}");
    assert_eq!(r.sound[0], r.sound[1]);
}

#[test]
fn other_sample_rates_are_converted_cleanly() {
    let (p, _) = with_audio(wav("cd", 44100, &sine(44100, 5000.0, 1.0, 0.5)), 1.0);
    let x = &play(&p).sound[0][4800..43200].to_vec();
    near(level(x, 5000.0), 0.5, 0.002, "level");
    let want = level(x, 5000.0) / 2f32.sqrt();
    near(rms(x), want, 0.0005, "nothing but the tone");
}

#[test]
fn notes_start_and_stop_on_the_exact_sample() {
    let r = play(&synth(plain(), 69, 1.0, 1.0));
    let x = &r.sound[0];
    assert_eq!(peak(&x[..RATE as usize]), 0.0);
    assert!(peak(&x[RATE as usize..RATE as usize + 100]) > 0.01);
    near(level(&x[52800..91200], 440.0), 0.32, 0.01, "A4 is 440 Hz");
    assert!(peak(&x[RATE as usize * 2 + 4800..]) < 0.001, "ends after its release");
}

#[test]
fn live_playback_equals_export() {
    let mut p = synth(Synth::default(), 57, 0.0, 2.5);
    let t = p.tracks[1].id;
    p.add_effect(t, EffectKind::preset("reverb").unwrap(), None).unwrap();
    p.add_effect(MASTER, EffectKind::preset("compressor").unwrap(), None).unwrap();
    let file = play(&p).sound;
    let mut b = Builder::new(RATE, Box::new(NoPlugins), false);
    let mut m = Mixer::new(RATE);
    m.swap(b.plan(&p));
    m.play();
    let (mut l, mut r) = (vec![0.0; RATE as usize * 3], vec![0.0; RATE as usize * 3]);
    // Sound cards ask for odd sizes, and edits arrive at any time.
    for (i, (l, r)) in l.chunks_mut(441).zip(r.chunks_mut(441)).enumerate() {
        if i % 50 == 7 {
            m.swap(b.plan(&p));
        }
        m.process(l, r);
    }
    let worst = l.iter().zip(&file[0]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 0.004, "differs by {worst}");
    assert!(peak(&l) > 0.05);
}

/// A song in which tracks feed others in many ways gives the very same numbers on any number of cores.
#[test]
fn many_cores_sound_like_one() {
    let mut p = synth(Synth::default(), 57, 0.0, 1.5);
    let q = p.patterns[0].id;
    let mut buses = vec![];
    for i in 0..6 {
        let b = p.add_track(&format!("Shared {i}"), Source::Bus);
        p.add_effect(b, EffectKind::preset(["reverb", "chorus", "limiter", "saturator", "delay", "compressor"][i]).unwrap(), None).unwrap();
        buses.push(b);
    }
    for i in 0..30 {
        let t = p.add_instrument(&format!("Track {i}"), Instrument::Synth(Synth::default()));
        p.add_effect(t, EffectKind::preset(["limiter", "eq", "chorus"][i % 3]).unwrap(), None).unwrap();
        p.add_clip(t, i as f64 * 0.04, 1.0, Content::Pattern { pattern: q }).unwrap();
        let track = p.tracks.iter_mut().find(|x| x.id == t).unwrap();
        (track.gain_db, track.pan) = (-25.0, (i % 5) as f32 * 0.4 - 0.8);
        track.sends = vec![Send { to: buses[i % 6], gain_db: -6.0 }, Send { to: buses[(i + 2) % 6], gain_db: -9.0 }];
        if i % 4 == 0 { track.output = Some(buses[i % 5]) }
    }
    for i in 0..5 { p.tracks.iter_mut().find(|t| t.id == buses[i]).unwrap().sends = vec![Send { to: buses[i + 1], gain_db: -8.0 }] }
    let r = &Request { rate: RATE, stems: buses.clone(), ..Default::default() };
    let one = render(&p, Box::new(NoPlugins), r, |_| true).unwrap();
    assert!(peak(&one.sound[0]) > 0.01);
    // The number changes on the way, as it does when others need them.
    let mut asked = 0;
    let many = render_on(&p, Box::new(NoPlugins), r, || { asked += 1; [4, 2, 1, 3][asked % 4] }, |_| true).unwrap();
    assert!(one.sound == many.sound, "not the same on several cores");
    for (a, b) in one.stems.iter().zip(&many.stems) { assert!(a.1 == b.1, "a shared track differs") }
    // The same live, where they sleep when there is little to do.
    let live = |cores: usize| {
        let mut m = Mixer::new(RATE);
        m.set_cores(cores, true);
        let mut b = Builder::new(RATE, Box::new(NoPlugins), false);
        m.swap(b.plan(&p));
        m.play();
        let (mut l, mut r) = (vec![0.0; RATE as usize * 2], vec![0.0; RATE as usize * 2]);
        for (i, (l, r)) in l.chunks_mut(441).zip(r.chunks_mut(441)).enumerate() {
            if i % 40 == 9 { m.swap(b.plan(&p)); }
            m.process(l, r);
        }
        [l, r]
    };
    assert!(live(1) == live(4), "not the same live");
}

#[test]
fn sampler_pitches_and_chooses_zones() {
    let mut p = synth(plain(), 72, 0.0, 1.0);
    let zone = |name: &str, hz, low, high| Zone { path: wav(name, RATE, &sine(RATE, hz, 2.0, 0.5)), root: 60.0, low_key: low, high_key: high, ..Default::default() };
    p.tracks[1].source = Source::Instrument(Arc::new(Instrument::Sampler { zones: vec![zone("low", 300.0, 0, 65), zone("high", 500.0, 66, 127)], envelope: Envelope::default() }));
    let x = &play(&p).sound[0][9600..38400].to_vec();
    near(level(x, 1000.0), 0.5, 0.01, "an octave up");
    assert!(level(x, 600.0) < 0.001, "the other zone stays silent");
}

#[test]
fn mute_solo_sends_and_groups() {
    let (mut p, a) = with_audio(wav("a", RATE, &sine(RATE, 500.0, 1.0, 0.2)), 1.0);
    let (b, hall) = (p.add_track("B", Source::Recordings), p.add_track("Hall", Source::Bus));
    p.add_clip(b, 0.0, 1.0, audio(wav("b", RATE, &sine(RATE, 900.0, 1.0, 0.2)), 1.0)).unwrap();
    for t in [a, b] {
        p.track_mut(t).unwrap().sends.push(Send { to: hall, gain_db: -6.0206 });
    }
    let hear = |p: &Project| {
        let x = play(p).sound[0][4800..43200].to_vec();
        (level(&x, 500.0), level(&x, 900.0))
    };
    let (x, y) = hear(&p);
    near(x, 0.3, 0.001, "dry and half through the send");
    near(y, 0.3, 0.001, "both tracks");
    let mut q = p.clone();
    q.track_mut(a).unwrap().solo = true;
    let (x, y) = hear(&q);
    near(x, 0.3, 0.001, "solo keeps its own send");
    near(y, 0.0, 0.001, "and silences the other");
    let mut q = p.clone();
    q.track_mut(hall).unwrap().solo = true;
    near(hear(&q).0, 0.1, 0.001, "soloing the hall plays only what reaches it");
    let mut q = p.clone();
    q.track_mut(a).unwrap().mute = true;
    near(hear(&q).0, 0.0, 0.001, "muted track");
}

#[test]
fn delays_inside_effects_are_evened_out() {
    // The same sound on two tracks, one through a limiter that is late but does nothing.
    let click: Vec<f32> = (0..RATE).map(|i| if i == 1000 { 0.25 } else { 0.0 }).collect();
    let (mut p, a) = with_audio(wav("click", RATE, &click), 1.0);
    let Content::Audio { path, .. } = p.clips[0].content.clone() else { panic!() };
    let b = p.add_track("B", Source::Recordings);
    p.add_clip(b, 0.0, 1.0, audio(path, 1.0)).unwrap();
    let e = p.add_effect(a, EffectKind::preset("limiter").unwrap(), None).unwrap();
    let x = &play(&p).sound[0];
    near(x[1000], 0.5, 1e-4, "both clicks land together, on time");
    assert!(x.iter().enumerate().all(|(i, v)| i == 1000 || v.abs() < 1e-4));
    p.effect_mut(e).unwrap().mix = 0.5;
    near(play(&p).sound[0][1000], 0.5, 1e-4, "also when mixed with the untouched sound");
}

#[test]
fn limiter_holds_its_ceiling() {
    // Loud bursts, and a tone whose real peaks fall between samples.
    let data: Vec<f32> = (0..RATE).map(|i| { let t = i as f32 / RATE as f32; (t * 12000.0 * std::f32::consts::TAU + 0.785).sin() * if (t * 7.0).fract() < 0.3 { 0.95 } else { 0.2 } }).collect();
    let (mut p, _) = with_audio(wav("loud", RATE, &data), 1.0);
    p.add_effect(MASTER, EffectKind::Limiter { gain_db: 9.0, ceiling_db: -1.0, release_ms: 80.0 }, None).unwrap();
    let x = &play(&p).sound[0];
    let fine = kanade_engine::sample::resample(x, RATE, RATE * 4);
    let (top, real) = (db(peak(x)), db(peak(&fine)));
    assert!(top <= -1.0 && real <= -0.9, "samples reach {top} dB, the real wave {real} dB");
    assert!(real > -2.5, "but it is not needlessly quiet: {real} dB");
}

#[test]
fn eq_and_compressor_do_what_their_numbers_say() {
    let bands = vec![Band { shape: Shape::Bell, hz: 1000.0, gain_db: 6.0, q: 1.0 }, Band { shape: Shape::LowCut, hz: 200.0, gain_db: 0.0, q: 0.7 }];
    for hz in [100.0, 1000.0, 3000.0] {
        let (mut p, a) = with_audio(wav(&format!("eq{hz}"), RATE, &sine(RATE, hz, 1.0, 0.1)), 1.0);
        p.add_effect(a, EffectKind::Eq { bands: bands.clone() }, None).unwrap();
        let x = &play(&p).sound[0][9600..43200].to_vec();
        near(db(level(x, hz) / 0.1), dsp::eq_response(&bands, hz, RATE as f32), 0.05, "EQ as drawn");
    }
    // A square wave has a steady level: -6 dB in, threshold -18, ratio 4: 9 dB down.
    let square: Vec<f32> = (0..RATE).map(|i| if i / 48 % 2 == 0 { 0.5 } else { -0.5 }).collect();
    let (mut p, a) = with_audio(wav("square", RATE, &square), 1.0);
    p.add_effect(a, EffectKind::Compressor { threshold_db: -18.0, ratio: 4.0, attack_ms: 5.0, release_ms: 50.0, knee_db: 0.0, makeup_db: 0.0 }, None).unwrap();
    near(db(rms(&play(&p).sound[0][24000..43200])), -15.0, 0.15, "compressed level");
}

#[test]
fn reverb_fades_in_the_time_it_says() {
    let mut data = vec![0.0; RATE as usize / 4];
    data[..2400].copy_from_slice(&sine(RATE, 700.0, 0.05, 0.8));
    let (mut p, a) = with_audio(wav("verb", RATE, &data), 0.25);
    p.add_effect(a, EffectKind::Reverb { size: 2.0, damping: 0.0, predelay_ms: 0.0, low_cut_hz: 0.0, width: 1.0 }, None).unwrap();
    let x = &play(&p).sound[0];
    let at = |s: f32| db(rms(&x[(s * RATE as f32) as usize..][..9600]));
    near((at(0.4) - at(1.4)) * 2.0, 60.0, 9.0, "dB lost in 2 seconds");
}

#[test]
fn automation_loops_and_edits_while_playing() {
    let (mut p, a) = with_audio(wav("long", RATE, &vec![0.5; RATE as usize * 2]), 2.0);
    p.automation.push(Automation { id: 99, target: Target::TrackGain { track: a }, points: vec![(0.5, 0.0), (1.5, -20.0)] });
    let x = &play(&p).sound[0];
    near(db(x[RATE as usize] / 0.5), -10.0, 0.1, "half way down");
    near(db(x[RATE as usize * 7 / 4] / 0.5), -20.0, 0.1, "at the end");
    p.automation.clear();

    p.loop_range = Some((0.5, 1.0));
    let mut b = Builder::new(RATE, Box::new(NoPlugins), false);
    let mut m = Mixer::new(RATE);
    m.swap(b.plan(&p));
    m.play();
    let (mut l, mut r) = (vec![0.0; 1000], vec![0.0; 1000]);
    for _ in 0..200 {
        m.process(&mut l, &mut r);
    }
    assert!((24000..48000).contains(&m.position()), "stays inside the loop: {}", m.position());
    // Turning a track down while it plays glides instead of clicking.
    p.track_mut(a).unwrap().gain_db = -96.0;
    m.swap(b.plan(&p));
    let before = l[999];
    m.process(&mut l, &mut r);
    let step = l.iter().fold((before, 0f32), |(old, most), x| (*x, most.max((x - old).abs()))).1;
    assert!(step < 0.01 && l[999] == 0.0, "largest jump {step}, end {}", l[999]);
}

/// The loudness of a pattern moves within held notes, goes to each place it is put, and leaves other patterns alone.
#[test]
fn a_swell_belongs_to_its_pattern() {
    let mut p = with_audio("none".into(), 1.0).0;
    p.clips.clear();
    let t = p.add_track("A", Source::Instrument(Arc::new(Instrument::Sampler { zones: vec![Zone { path: wav("steady", RATE, &sine(RATE, 440.0, 6.0, 0.2)), root: 69.0, ..Default::default() }], envelope: Envelope { attack: 0.001, decay: 0.0, sustain: 1.0, release: 0.01 } })));
    p.track_mut(t).unwrap().output = Some(MASTER);
    let mut put = |swell: Vec<(f64, f32)>, at: &[f64]| {
        let q = p.add_pattern("q", 4.0);
        let x = p.pattern_mut(q).unwrap();
        x.notes.push(Note::new(0.0, 4.0, 69, 127));
        x.set_swell(swell).unwrap();
        at.iter().for_each(|b| { p.add_clip(t, *b, 4.0, Content::Pattern { pattern: q }).unwrap(); });
    };
    put(vec![(3.0, 0.0), (0.0, -24.0)], &[0.0, 8.0]);
    put(vec![], &[4.0]);
    let x = &play(&p).sound[0];
    let at = |s: f64| db(rms(&x[(s * RATE as f64) as usize - 1200..][..2400]));
    let full = at(6.0);
    for start in [0.0, 8.0] { for (beat, want) in [(1.5, -12.0), (2.25, -6.0), (3.4, 0.0)] { near(at(start + beat) - full, want, 0.4, "the swell") } }
    near(at(4.6), full, 0.2, "a pattern without one");
}

#[test]
fn missing_files_and_plugins_are_reported_not_fatal() {
    let (mut p, a) = with_audio("C:/nowhere/x.wav".into(), 1.0);
    p.add_effect(a, EffectKind::Plugin(PluginRef { path: "C:/x.vst3".into(), class: "00".into(), name: "Ozone 11".into(), wheel: 2.0, state: Default::default() }), None).unwrap();
    let r = render(&p, Box::new(NoPlugins), &Request::default(), |_| true).unwrap();
    assert_eq!(r.problems.len(), 2, "{:?}", r.problems);
    assert!(render(&Project::default(), Box::new(NoPlugins), &Request::default(), |_| true).is_err());
}

#[test]
fn playing_from_the_middle_of_a_note_still_plays_it() {
    let p = synth(plain(), 57, 0.0, 2.0);
    let r = render(&p, Box::new(NoPlugins), &Request { rate: RATE, range: Some((1.0, 4.0)), ..Default::default() }, |_| true).unwrap();
    let x = &r.sound[0];
    let second = RATE as usize;
    assert!(rms(&x[second / 10..second * 9 / 10]) > 0.05);
    assert!(rms(&x[second * 3 / 2..second * 2]) < 1e-4, "and it ends when it should");
}

#[test]
fn recordings_can_be_cut_turned_and_changed_alone() {
    let data: Vec<f32> = (0..RATE as usize).map(|i| (i as f32 * 0.05).sin() * 0.3 + i as f32 * 4e-6).collect();
    let (p, track) = with_audio(wav("cut", RATE, &data), 1.0);
    let whole = play(&p).sound[0][..RATE as usize].to_vec();
    // A cut alone is not heard.
    let mut q = p.clone();
    let first = q.clips[0].id;
    let second = q.cut_clip(first, 0.4).unwrap();
    assert!(q.cut_clip(first, 0.4).is_err());
    let x = play(&q).sound[0].clone();
    let worst = whole.iter().zip(&x).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
    assert!(worst < 1e-5, "a cut changes the sound by {worst}");
    // Backwards.
    let mut r = p.clone();
    if let Content::Audio { reverse, .. } = &mut r.clips[0].content { *reverse = true }
    let y = play(&r).sound[0].clone();
    near(y[1000], data[RATE as usize - 1001], 1e-6, "the end comes first");
    // Pieces change places, and one of them alone goes through an effect.
    q.clip_mut(second).unwrap().start = 0.0;
    q.clip_mut(first).unwrap().start = 0.6;
    near(play(&q).sound[0][4800], data[19200 + 4800], 1e-5, "the second piece comes first");
    q.add_effect(second, EffectKind::Eq { bands: vec![Band { shape: Shape::Bell, hz: 382.0, gain_db: -18.0, q: 0.3 }] }, None).unwrap();
    let z = play(&q).sound[0].clone();
    assert!(rms(&z[4800..24000]) < rms(&whole[24000..43200]) * 0.6, "its effect is heard");
    near(z[28800 + 4800], data[4800], 1e-5, "and leaves the other piece alone");
    q.track_mut(track).unwrap().mute = true;
    assert_eq!(peak(&play(&q).sound[0]), 0.0, "its track still rules over it");
}

fn patch(x: &str) -> Patch {
    serde_json::from_str(x).unwrap()
}
fn with_patch(x: &str, pitch: u8, length: f64) -> Project {
    let mut p = synth(plain(), pitch, 0.0, length);
    let t = p.tracks[1].id;
    p.set_sound(t, Instrument::Patch(patch(x))).unwrap();
    p
}

#[test]
fn a_patch_sounds_as_it_is_described() {
    let tone = r#"{"parts": [{"name": "env", "part": "envelope", "attack": 0.001, "decay": 0.1, "sustain": 1, "release": 0.02}, {"name": "tone", "part": "wave", "shape": "sine", "hz": "hz * 2"}], "out": "tone * env"}"#;
    let r = play(&with_patch(tone, 57, 2.0));
    near(level(&r.sound[0][24000..72000], 440.0), 0.32, 0.01, "an octave above A3");
    assert!(peak(&r.sound[0][RATE as usize * 2 + 9600..]) < 0.001, "ends with its envelope");

    // A string is in tune, high and low, and goes on to ring by itself.
    let string = r#"{"parts": [{"name": "env", "part": "envelope", "attack": 0.0005, "decay": 0.01, "sustain": 0, "release": 0.01}, {"name": "air", "part": "noise"},
        {"name": "string", "part": "delay", "input": "air * env", "seconds": "1 / hz", "feedback": 0.995, "damping": 0.3, "longest": 0.05}], "out": "string"}"#;
    for (pitch, hz) in [(45, 110f32), (69, 440.0), (93, 1760.0)] {
        let x = play(&with_patch(string, pitch, 3.0)).sound[0][4800..52800].to_vec();
        let best = (-60i32..=60).map(|c| (level(&x, hz * 2f32.powf(c as f32 / 1200.0)), c)).max_by(|a, b| a.0.total_cmp(&b.0)).unwrap();
        assert!(best.1.abs() <= 5 && best.0 > 1e-6, "{hz} Hz is off by {} cents, level {}", best.1, best.0);
    }
}

#[test]
fn a_patch_can_be_an_effect() {
    let (mut p, t) = with_audio(wav("patched", RATE, &sine(RATE, 440.0, 2.0, 0.5)), 2.0);
    let e = p.add_effect(t, EffectKind::Patch(patch(r#"{"knobs": [{"name": "much", "value": 0.5}], "parts": [{"name": "same", "part": "slow", "input": "left", "seconds": 0}], "out": "left * much", "right": "left / 0 + sqrt(0 - 1) + min(right, same) * 0.25"}"#)), None).unwrap();
    let r = play(&p);
    near(level(&r.sound[0][4800..86400], 440.0), 0.25, 0.002, "left");
    near(level(&r.sound[1][4800..86400], 440.0), 0.125, 0.002, "right");
    // Its knobs can be moved over time, from 0 at their lowest to 1 at their highest.
    p.automation.push(Automation { id: 900, target: Target::PluginParam { owner: e, param: 0 }, points: vec![(0.0, 0.0), (1.0, 0.0), (1.01, 1.0)] });
    let r = play(&p);
    assert!(peak(&r.sound[0][9600..45000]) < 0.001);
    near(level(&r.sound[0][57600..86400], 440.0), 0.5, 0.004, "turned up");
}

/// The smallest SoundFont that plays one looped sine, recorded as A4.
fn font() -> PathBuf {
    let riff = |id: &[u8], body: Vec<u8>| { let mut f = id.to_vec(); f.extend((body.len() as u32).to_le_bytes()); let odd = body.len() % 2 == 1; f.extend(body); if odd { f.push(0) } f };
    let list = |kind: &[u8], parts: Vec<Vec<u8>>| riff(b"LIST", [kind.to_vec(), parts.concat()].concat());
    let name = |t: &str| { let mut n = t.as_bytes().to_vec(); n.resize(20, 0); n };
    let words = |l: &[u16]| l.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    // A turn lasts 100 samples at 44000 Hz, which is 440 Hz.
    let sound: Vec<u8> = (0..4800 + 46).flat_map(|i| (((i as f64 * std::f64::consts::TAU / 100.0).sin() * 16000.0) as i16).to_le_bytes()).collect();
    let preset = |n: &str, bag: u16| [name(n), words(&[0, 0, bag]), vec![0; 12]].concat();
    let sample = |n: &str, end: u32| [name(n), [0, end, if end > 0 { 100 } else { 0 }, if end > 0 { 4700 } else { 0 }, if end > 0 { 44000 } else { 0 }].iter().flat_map(|x: &u32| x.to_le_bytes()).collect(), vec![69, 0], words(&[0, if end > 0 { 1 } else { 0 }])].concat();
    let info = list(b"INFO", vec![riff(b"ifil", words(&[2, 1])), riff(b"isng", b"EMU8000\0".to_vec()), riff(b"INAM", b"Test\0\0".to_vec())]);
    let data = list(b"pdta", vec![
        riff(b"phdr", [preset("Tone", 0), preset("EOP", 1)].concat()),
        riff(b"pbag", words(&[0, 0, 1, 0])),
        riff(b"pmod", vec![0; 10]),
        riff(b"pgen", words(&[41, 0, 0, 0])),
        riff(b"inst", [name("Tone"), words(&[0]), name("EOI"), words(&[1])].concat()),
        riff(b"ibag", words(&[0, 0, 2, 0])),
        riff(b"imod", vec![0; 10]),
        riff(b"igen", words(&[54, 1, 53, 0, 0, 0])),
        riff(b"shdr", [sample("Tone", 4800), sample("EOS", 0)].concat()),
    ]);
    let path = std::env::temp_dir().join(format!("kanade-{}-tone.sf2", std::process::id()));
    std::fs::write(&path, riff(b"RIFF", [b"sfbk".to_vec(), info, list(b"sdta", vec![riff(b"smpl", sound)]), data].concat())).unwrap();
    path
}

/// The pitch of a plain tone around a moment, in semitones above A4.
fn pitch(x: &[f32], at: f32) -> f32 {
    let from = (at * RATE as f32) as usize;
    let x = &x[from - 600..from + 600];
    let up: Vec<f32> = (1..x.len()).filter(|i| x[i - 1] < 0.0 && x[*i] >= 0.0).map(|i| i as f32 - x[i] / (x[i] - x[i - 1])).collect();
    assert!(up.len() > 3, "nothing sounds at {at}");
    12.0 * (RATE as f32 * (up.len() - 1) as f32 / (up[up.len() - 1] - up[0]) / 440.0).log2()
}

#[test]
fn notes_slide_fall_and_waver_in_every_instrument() {
    let e = plain().amp;
    let zone = Zone { path: wav("bend", RATE, &sine(RATE, 440.0, 12.0, 0.5)), low_key: 0, high_key: 127, low_velocity: 0, high_velocity: 127, root: 69.0, gain_db: 0.0, pan: 0.0, loop_range: None, one_shot: false, skip: 0.0 };
    let patch: Patch = serde_json::from_value(serde_json::json!({"name": "Tone", "voices": 4, "parts": [{"name": "e", "part": "envelope", "attack": 0.001, "decay": 0.1, "sustain": 1, "release": 0.02}, {"name": "w", "part": "wave", "shape": "sine", "hz": "hz"}], "out": "w * e"})).unwrap();
    for (what, i) in [("synth", Instrument::Synth(plain())), ("sampler", Instrument::Sampler { zones: vec![zone], envelope: e }), ("patch", Instrument::Patch(patch)), ("font", Instrument::SoundFont { path: font(), bank: 0, program: 0 })] {
        let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 60.0 }], ..Default::default() };
        let c = p.add_instrument("One", i);
        let q = p.add_pattern("P", 10.0);
        p.pattern_mut(q).unwrap().notes = notation::melody("A4:1 ~C5:1 ~B4<0/.5:1 r:1 A4<-3/.6:1 A4>2/.5:1 r:1 A4%50/.5:2", 0.0, 100).unwrap().0;
        p.add_clip(c, 0.0, 10.0, Content::Pattern { pattern: q }).unwrap();
        let x = &play(&p).sound[0];
        let own = if what == "font" { pitch(x, 0.5) } else { 0.0 };
        assert!(own.abs() < 0.02, "{what}: the test tone is off by {own}");
        for (at, want, by) in [(0.5, 0.0, 0.03), (1.5, 3.0, 0.03), (2.25, 2.3, 0.12), (2.8, 2.0, 0.03), (4.03, -2.83, 0.15), (4.3, -0.9, 0.15), (4.8, 0.0, 0.03), (5.4, 0.0, 0.03), (5.96, 2.0, 0.15), (7.4, 0.0, 0.03)] {
            near(pitch(x, at) - own, want, by, &format!("{what} at {at}"));
        }
        // The joined note goes on: nothing falls silent, and nothing strikes anew.
        for k in 0..20 { near(rms(&x[47000 + k * 200..][..800]), rms(&x[24000..40000]), 0.18 * rms(&x[24000..40000]) + 0.01, &format!("{what} goes on")); }
        let waver: Vec<f32> = (0..55).map(|k| pitch(x, 8.1 + k as f32 * 0.01) - own).collect();
        let (lo, hi) = waver.iter().fold((9f32, -9f32), |m, v| (m.0.min(*v), m.1.max(*v)));
        assert!((-0.6..-0.32).contains(&lo) && (0.32..0.6).contains(&hi), "{what}: wavers from {lo} to {hi}");
        // It speaks softly while it slides in, runs out of air as it falls, and is heard in loudness as well.
        let loud = |a: f32, b: f32| rms(&x[(a * RATE as f32) as usize..(b * RATE as f32) as usize]);
        assert!(loud(4.03, 4.08) < 0.75 * loud(4.7, 4.9) && loud(5.93, 5.98) < 0.6 * loud(5.2, 5.4), "{what}: slides and falls are softer");
        let l: Vec<f32> = (0..55).map(|k| loud(8.1 + k as f32 * 0.01, 8.12 + k as f32 * 0.01)).collect();
        assert!(l.iter().fold(9f32, |m, v| m.min(*v)) < 0.86 * l.iter().fold(0f32, |m, v| m.max(*v)), "{what}: loudness wavers too");
    }
}

#[test]
fn notes_swell_in_every_instrument() {
    let zone = Zone { path: wav("swell", RATE, &sine(RATE, 440.0, 12.0, 0.5)), low_key: 0, high_key: 127, low_velocity: 0, high_velocity: 127, root: 69.0, gain_db: 0.0, pan: 0.0, loop_range: None, one_shot: false, skip: 0.0 };
    let patch = |out: &str| Instrument::Patch(serde_json::from_value(serde_json::json!({"name": "Tone", "voices": 4, "parts": [{"name": "e", "part": "envelope", "attack": 0.001, "decay": 0.1, "sustain": 1, "release": 0.02}, {"name": "w", "part": "wave", "shape": "sine", "hz": "hz"}], "out": out})).unwrap());
    for (what, i) in [("synth", Instrument::Synth(plain())), ("sampler", Instrument::Sampler { zones: vec![zone], envelope: plain().amp }), ("patch without strength", patch("w * e")), ("patch", patch("w * e * velocity")), ("font", Instrument::SoundFont { path: font(), bank: 0, program: 0 })] {
        let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 60.0 }], ..Default::default() };
        let c = p.add_instrument("One", i);
        let q = p.add_pattern("P", 10.0);
        p.pattern_mut(q).unwrap().notes = notation::melody("A4:4^8 r:1 A4:4^-8", 0.0, 100).unwrap().0;
        p.add_clip(c, 0.0, 10.0, Content::Pattern { pattern: q }).unwrap();
        let x = &play(&p).sound[0];
        let db = |at: f32| 20.0 * rms(&x[(at * RATE as f32) as usize..][..2000]).log10();
        let full = db(1.8);
        for (at, want) in [(0.15, -8.0), (3.9, -8.0), (5.1, 0.0), (7.0, -4.0), (8.8, -7.6)] { near(db(at) - full, want, 1.2, &format!("{what} at {at}")) }
    }
}

#[test]
fn a_moving_note_can_be_entered_midway_and_edited_while_it_sounds() {
    let mut p = synth(plain(), 69, 0.0, 4.0);
    let q = p.patterns[0].id;
    p.pattern_mut(q).unwrap().notes = notation::melody("A4:1 ~D5:3", 0.0, 100).unwrap().0;
    let mut b = Builder::new(RATE, Box::new(NoPlugins), false);
    let mut m = Mixer::new(RATE);
    m.swap(b.plan(&p));
    m.seek(RATE as i64 * 2);
    m.play();
    let (mut l, mut r) = (vec![0.0; RATE as usize], vec![0.0; RATE as usize]);
    for (i, (l, r)) in l.chunks_mut(441).zip(r.chunks_mut(441)).enumerate() {
        if i % 20 == 7 { m.swap(b.plan(&p)); }
        m.process(l, r);
    }
    for at in [0.05, 0.3, 0.9] { near(pitch(&l, at), 5.0, 0.03, "D5 all along") }
}

/// Recordings at other rates keep their pitch, their level and their length.
#[test]
fn recordings_are_brought_to_the_engines_rate() {
    for (from, to) in [(44100, 48000), (48000, 44100), (44100, 96000), (96000, 48000), (22257, 48000)] {
        let wave = |rate: u32, n: usize| -> Vec<f32> { (0..n).map(|i| (i as f64 * 1000.0 / rate as f64 * std::f64::consts::TAU).sin() as f32 * 0.5).collect() };
        let new = kanade_engine::sample::resample(&wave(from, from as usize), from, to);
        assert_eq!(new.len(), to as usize, "{from} to {to}");
        // Its ends are cut off sharply, which rings a little.
        let (a, b) = (2000, to as usize - 2000);
        let far = new[a..b].iter().zip(&wave(to, to as usize)[a..b]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(far < 1e-4, "{from} to {to}: {far} apart");
    }
}

/// Many recordings are read at once, and one that is missing stops none of the others.
#[test]
fn many_recordings_are_read_at_once() {
    let dir = std::env::temp_dir().join(format!("kanade-many-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut files: Vec<std::path::PathBuf> = (0..12).map(|i| {
        let f = dir.join(format!("{i}.sound"));
        let mut w = kanade_engine::reel::Writer::new(&f, 44100).unwrap();
        let x = vec![(i + 1) as f32 * 0.05; 4410];
        w.push([&x, &x]).unwrap();
        w.finish().unwrap();
        f
    }).collect();
    files.insert(5, dir.join("missing.wav"));
    let mut l = kanade_engine::Library::new(48000);
    l.fetch(files.iter());
    assert_eq!(l.loading.done.load(std::sync::atomic::Ordering::Relaxed), 13);
    for (i, f) in files.iter().enumerate() {
        if i == 5 { assert!(l.sample(f).is_err()); continue }
        let s = l.sample(f).unwrap();
        let n = if i > 5 { i } else { i + 1 };
        assert!(s.rate == 48000 && s.len() == 4800 && (s.left[2400] - n as f32 * 0.05).abs() < 1e-3, "{i}: {}", s.left[2400]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}
