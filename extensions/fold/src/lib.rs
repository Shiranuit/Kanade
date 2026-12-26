//! Folds a wave back whenever it would become too loud. Quiet tones stay as they are, loud ones grow many overtones.

use kanade_extension::*;

struct Fold {
    before: f32,
}

impl Extension for Fold {
    const ABOUT: &str = r#"{
        "name": "fold", "about": "Folds a wave back whenever it gets too loud, for metallic overtones", "author": "Kanade", "licence": "MIT OR Apache-2.0",
        "inputs": [
            { "name": "input", "about": "The sound to fold. Plain tones suit best", "low": -1, "high": 1 },
            { "name": "drive", "about": "How loud it goes in: the more, the more folds", "value": 2, "low": 0, "high": 12 },
            { "name": "lean", "about": "Folds one side more than the other", "value": 0, "low": -1, "high": 1 }
        ]
    }"#;

    fn new(_rate: f32) -> Self {
        Self { before: 0.0 }
    }

    fn run(&mut self, [input, drive, lean, ..]: [&[f32]; 8], left: &mut [f32], _right: &mut [f32]) {
        let fold = |x: f32| (x * core::f32::consts::FRAC_PI_2).sin();
        for i in 0..left.len() {
            let x = input[i] * drive[i] + lean[i];
            // The value halfway to the last one, so that fewer false tones appear.
            left[i] = 0.5 * (fold(x) + fold((x + self.before) * 0.5));
            self.before = x;
        }
    }
}

extension!(Fold);
