//! Boxes worked out for all voices of a chord at once. Each voice gets the very same numbers as by itself, so what stands
//! here must stay step by step what stands in `alone` and in `bodies`.
//!
//! `W` is for how many voices there is room: 4 or 8, as processors work out so many numbers at once.

use super::*;
use crate::bodies::Line;

type States<'a, 'b> = &'a mut [Option<&'b mut State>; CHORD];

/// The rows of all voices, and which of them a box reads and writes.
pub(super) struct Rows<'a> {
    pub all: &'a mut [Row],
    pub size: usize,
    pub input: [usize; extension::INPUTS],
    pub out: usize,
}

impl Rows<'_> {
    /// An input of all voices, sample by sample.
    #[inline(always)]
    fn get<const W: usize>(&self, input: usize, many: usize) -> [[f32; W]; PIECE] {
        let mut x = [[0.0; W]; PIECE];
        for (k, rows) in self.all.chunks_exact(self.size).take(many).enumerate() {
            let row = &rows[self.input[input]];
            for i in 0..PIECE { x[i][k] = row[i] }
        }
        x
    }
    /// An input as it is at one sample.
    #[inline(always)]
    fn at(&self, input: usize, voice: usize, sample: usize) -> f32 {
        self.all[voice * self.size + self.input[input]][sample]
    }
    #[inline(always)]
    fn put<const W: usize>(&mut self, x: &[[f32; W]; PIECE], many: usize) {
        for (k, rows) in self.all.chunks_exact_mut(self.size).take(many).enumerate() {
            let row = &mut rows[self.out];
            for i in 0..PIECE { row[i] = x[i][k] }
        }
    }
}

/// Takes one kind of state apart for all voices.
macro_rules! each {
    ($states:expr, $k:ident, $state:pat => $do:expr) => { for ($k, s) in $states.iter_mut().flatten().enumerate() { if let $state = &mut **s { $do } } };
}

/// False for boxes that gain nothing from this, or where the voices differ too much.
#[inline(always)]
pub(super) fn run(kind: &PartKind, states: States, rows: &mut Rows, n: usize, rate: f32) -> bool {
    if states[4].is_some() { wide::<8>(kind, states, rows, n, rate) } else { wide::<4>(kind, states, rows, n, rate) }
}

#[inline(always)]
fn wide<const W: usize>(kind: &PartKind, states: States, rows: &mut Rows, n: usize, rate: f32) -> bool {
    let many = states.iter().flatten().count();
    match kind {
        PartKind::Filter { shape, .. } => filter::<W>(*shape, states, rows, many, n, rate),
        PartKind::Ladder { .. } => ladder::<W>(states, rows, many, n, rate),
        PartKind::Tone { .. } => tone::<W>(states, rows, many, n, rate),
        PartKind::String { .. } => return string::<W>(states, rows, many, n, rate),
        _ => return false,
    }
    true
}

#[inline(always)]
fn filter<const W: usize>(shape: Pass, states: States, rows: &mut Rows, many: usize, n: usize, rate: f32) {
    let x = rows.get::<W>(0, many);
    let (mut s, mut r) = ([[0.0f32; W]; 2], [[0.0f32; W]; 4]);
    each!(states, k, State::Filter { svf, .. } => (s[0][k], s[1][k]) = (svf.s[0], svf.s[1]));
    let mut out = [[0.0; W]; PIECE];
    for i in 0..n {
        if i % 8 == 0 {
            each!(states, k, State::Filter { rates, at, .. } => {
                let now = (rows.at(1, k, i), rows.at(2, k, i));
                if *at != now { (*at, *rates) = (now, SvfRates::new(now.0, now.1, rate)) }
                (r[0][k], r[1][k], r[2][k], r[3][k]) = (rates.0, rates.1, rates.2, rates.3);
            });
        }
        for k in 0..W {
            let v3 = x[i][k] - s[1][k];
            let v1 = r[0][k] * s[0][k] + r[1][k] * v3;
            let v2 = s[1][k] + r[1][k] * s[0][k] + r[2][k] * v3;
            let (a, b) = (2.0 * v1 - s[0][k], 2.0 * v2 - s[1][k]);
            let good = (a + b).is_finite();
            (s[0][k], s[1][k]) = (if good { a } else { 0.0 }, if good { b } else { 0.0 });
            out[i][k] = match shape { Pass::Low => v2, Pass::Band => v1, Pass::High => x[i][k] - r[3][k] * v1 - v2 };
        }
    }
    each!(states, k, State::Filter { svf, .. } => svf.s = [s[0][k], s[1][k]]);
    rows.put(&out, many);
}

#[inline(always)]
fn ladder<const W: usize>(states: States, rows: &mut Rows, many: usize, n: usize, rate: f32) {
    let [x, cut, resonance, drive] = [0, 1, 2, 3].map(|i| rows.get::<W>(i, many));
    let (mut steps, mut set, mut far) = ([[0.0f32; W]; 4], [0.0f32; W], [0.0f32; W]);
    each!(states, k, State::Ladder(b) => { for j in 0..4 { steps[j][k] = b.steps[j] } (set[k], far[k]) = b.set });
    let mut out = [[0.0; W]; PIECE];
    for i in 0..n {
        if set != cut[i] {
            for k in 0..many { if set[k] != cut[i][k] { (set[k], far[k]) = (cut[i][k], 1.0 - (-std::f32::consts::PI * cut[i][k].clamp(10.0, rate * 0.4) / rate).exp()) } }
        }
        for _ in 0..2 {
            for k in 0..W {
                let mut y = dsp::tanh(x[i][k] * drive[i][k] - 4.0 * resonance[i][k].clamp(0.0, 1.2) * steps[3][k]);
                for s in &mut steps {
                    s[k] += far[k] * (y - s[k]);
                    y = s[k];
                }
            }
        }
        out[i] = steps[3];
    }
    each!(states, k, State::Ladder(b) => {
        (b.steps, b.set) = (std::array::from_fn(|j| steps[j][k]), (set[k], far[k]));
        if !b.steps.iter().all(|s| s.is_finite()) { b.start() }
    });
    rows.put(&out, many);
}

#[inline(always)]
fn tone<const W: usize>(states: States, rows: &mut Rows, many: usize, n: usize, rate: f32) {
    let x = rows.get::<W>(0, many);
    let (mut b, mut a, mut s) = ([[[0.0f64; W]; 3]; 5], [[[0.0f64; W]; 2]; 5], [[[0.0f64; W]; 2]; 5]);
    each!(states, k, State::Tone(t) => {
        t.tune([1, 2, 3, 4, 5].map(|i| rows.at(i, k, 0)), rate);
        for j in 0..5 {
            for i in 0..3 { b[j][i][k] = t.bands[j].b[i] }
            for i in 0..2 { (a[j][i][k], s[j][i][k]) = (t.bands[j].a[i], t.state[j][i]) }
        }
    });
    let mut out = [[0.0; W]; PIECE];
    for i in 0..n {
        let mut y = x[i].map(|x| if x.is_finite() { x } else { 0.0 });
        for j in 0..5 {
            let (b, a, s) = (&b[j], &a[j], &mut s[j]);
            for k in 0..W {
                let x = y[k] as f64;
                let z = b[0][k] * x + s[0][k];
                s[0][k] = b[1][k] * x - a[0][k] * z + s[1][k];
                s[1][k] = b[2][k] * x - a[1][k] * z;
                y[k] = z as f32;
            }
        }
        out[i] = y;
    }
    each!(states, k, State::Tone(t) => for j in 0..5 { for i in 0..2 { t.state[j][i] = s[j][i][k] } });
    rows.put(&out, many);
}

#[inline(always)]
fn string<const W: usize>(states: States, rows: &mut Rows, many: usize, n: usize, rate: f32) -> bool {
    let (mut way, mut at, mut w, mut back) = ([[0.0f32; W]; 4], [0.0f32; W], [0.0f32; W], [0.0f32; W]);
    let (mut low, mut still, mut stiff) = ([0.0f32; W], [0.0f32; W], [[[0.0f32; W]; 2]; 4]);
    each!(states, k, State::String(s) => {
        let one;
        (w[k], one) = s.tune([rows.at(1, k, n - 1), rows.at(2, k, 0), rows.at(3, k, 0), rows.at(4, k, 0)], rate);
        for j in 0..4 { way[j][k] = one[j]; for i in 0..2 { stiff[j][i][k] = s.stiff[j][i] } }
        at[k] = rows.at(5, k, 0).clamp(0.0, 0.5);
        (low[k], still[k], back[k]) = (s.low, s.still, if s.back == 0.0 { one[2] } else { s.back });
    });
    let [dark, a, goal, keep] = way;
    // Whether it is stiff, and plucked at a place, is nearly always the same for all.
    let (stiffs, placed) = (a[..many].iter().filter(|a| **a != 0.0).count(), at[..many].iter().filter(|a| **a > 0.0).count());
    if stiffs % many != 0 || placed % many != 0 { return false }
    let (mut lines, mut plucks): ([Option<&mut Line>; W], [Option<&mut Line>; W]) = (std::array::from_fn(|_| None), std::array::from_fn(|_| None));
    each!(states, k, State::String(s) => (lines[k], plucks[k]) = (Some(&mut s.line), Some(&mut s.pluck)));
    // Where each voice reads, sample by sample: far away in its line, and near where it is plucked.
    let (mut far, mut near) = ([[0.0f32; PIECE]; W], [[3.0f32; PIECE]; W]);
    for (k, pluck) in plucks.iter().flatten().enumerate() {
        let (step, most) = ((goal[k] - back[k]) / n as f32, pluck.most());
        for i in 0..n {
            back[k] += step;
            far[k][i] = back[k];
            near[k][i] = (back[k] * at[k]).clamp(3.0, most);
        }
    }
    let mut done = 0;
    while done < n {
        let mut m = far[..many].iter().map(|f| bodies::ahead(&f[done..n])).min().unwrap_or(1);
        if placed > 0 { m = near[..many].iter().map(|f| bodies::ahead(&f[done..n])).min().unwrap_or(1).min(m) }
        let (mut y, mut push) = ([[0.0f32; W]; PIECE], [[0.0f32; W]; PIECE]);
        for k in 0..many {
            let (mut one, x) = ([0.0; PIECE], &rows.all[k * rows.size + rows.input[0]][done..done + m]);
            if let Some(l) = &lines[k] { l.read(&far[k][done..done + m], &mut one[..m]) }
            for i in 0..m { y[i][k] = one[i] }
            if placed > 0 && let Some(p) = &mut plucks[k] {
                p.read(&near[k][done..done + m], &mut one[..m]);
                for i in 0..m { push[i][k] = (x[i] - one[i]) * 0.75 }
                p.write(x);
            } else {
                for i in 0..m { push[i][k] = x[i] }
            }
        }
        for i in 0..m {
            for k in 0..W { low[k] += (y[i][k] - low[k]) * (1.0 - dark[k]) }
            let mut z = low;
            if stiffs > 0 {
                for s in &mut stiff {
                    for k in 0..W {
                        let o = a[k] * (z[k] - s[1][k]) + s[0][k];
                        (s[0][k], s[1][k]) = (z[k], o);
                        z[k] = o;
                    }
                }
            }
            for k in 0..W {
                still[k] += (z[k] - still[k]) * w[k] * 0.02;
                push[i][k] += (z[k] - still[k]) * keep[k];
            }
        }
        for (k, line) in lines.iter_mut().flatten().enumerate() {
            let mut one = [0.0; PIECE];
            for i in 0..m { one[i] = push[i][k] }
            line.write(&one[..m]);
            let out = &mut rows.all[k * rows.size + rows.out][done..done + m];
            for i in 0..m { out[i] = y[i][k] * 1.6 }
        }
        done += m;
    }
    each!(states, k, State::String(s) => {
        for j in 0..4 { s.stiff[j] = [stiff[j][0][k], stiff[j][1][k]] }
        (s.low, s.still, s.back) = (low[k], still[k], goal[k]);
    });
    true
}
