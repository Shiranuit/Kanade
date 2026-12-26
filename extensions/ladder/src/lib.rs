//! A filter like in the first synthesizers: four steps in a row, with what comes out fed back to the front.

use kanade_extension::*;

struct Ladder {
    rate: f32,
    steps: [f32; 4],
}

impl Extension for Ladder {
    const ABOUT: &str = r#"{
        "name": "ladder", "about": "A warm, steep filter that whistles when turned up, as in the first synthesizers", "author": "Kanade", "licence": "MIT OR Apache-2.0",
        "inputs": [
            { "name": "input", "about": "The sound to change", "low": -1, "high": 1 },
            { "name": "cut", "about": "Where it cuts, in Hz", "value": 900, "low": 20, "high": 18000 },
            { "name": "resonance", "about": "Above 1 it whistles by itself", "value": 0.4, "low": 0, "high": 1.2 },
            { "name": "drive", "about": "How hard it is pushed", "value": 1, "low": 0.1, "high": 8 }
        ]
    }"#;

    fn new(rate: f32) -> Self {
        Self { rate, steps: [0.0; 4] }
    }

    fn run(&mut self, [input, cut, resonance, drive, ..]: [&[f32]; 8], left: &mut [f32], _right: &mut [f32]) {
        for i in 0..left.len() {
            // Two half steps, so that it stays steady at high cuts.
            let g = 1.0 - (-core::f32::consts::PI * cut[i].clamp(10.0, self.rate * 0.4) / self.rate).exp();
            for _ in 0..2 {
                let mut x = (input[i] * drive[i] - 4.0 * resonance[i].clamp(0.0, 1.2) * self.steps[3]).tanh();
                for s in &mut self.steps {
                    *s += g * (x - *s);
                    x = *s;
                }
            }
            left[i] = self.steps[3];
        }
    }
}

extension!(Ladder);
