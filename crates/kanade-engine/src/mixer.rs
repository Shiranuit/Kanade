//! The audio thread's side: plays a plan block by block without ever waiting.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering::Relaxed};

use crate::gain;
use crate::plan::{AutoTarget, Moving, NotePlan, Plan, SLOTS, balance};
use crate::sample::Sample;
use crate::unit::{BLOCK, Context, Event, Unit};

const SCOPE: usize = 16384;
const ACTIVE: usize = 4096;

/// What the rest of the program may see while sound is running.
pub struct Shared {
    /// Samples from the start of the song.
    pub position: AtomicI64,
    pub playing: AtomicBool,
    /// Samples played since scenes began to run.
    pub staged: AtomicI64,
    /// When the start of the song was heard, had it played without a jump. On the clock of `devices::now`.
    pub origin: AtomicI64,
    /// Share of the available time spent making sound, in thousandths.
    pub load: AtomicU32,
    peaks: Vec<AtomicU32>,
    reduction: Vec<AtomicU32>,
    scope: Vec<AtomicU32>,
    scope_at: AtomicUsize,
    /// Level display whose sound the scope follows; anything unknown means the whole song.
    pub watch: AtomicUsize,
}

impl Default for Shared {
    fn default() -> Self {
        let zeros = |n| (0..n).map(|_| AtomicU32::new(0)).collect();
        Self { position: AtomicI64::new(0), playing: AtomicBool::new(false), staged: AtomicI64::new(0), origin: AtomicI64::new(0), load: AtomicU32::new(0), peaks: zeros(SLOTS * 2), reduction: zeros(SLOTS), scope: zeros(SCOPE * 2), scope_at: AtomicUsize::new(0), watch: AtomicUsize::new(usize::MAX) }
    }
}

impl Shared {
    /// The highest level of a mixer track since the last call, left and right.
    pub fn take_peak(&self, meter: usize) -> [f32; 2] {
        [0, 1].map(|i| self.peaks.get(meter * 2 + i).map_or(0.0, |p| f32::from_bits(p.swap(0, Relaxed))))
    }
    fn peak(&self, meter: usize, side: usize, value: f32) {
        // Bits of positive floats sort like the numbers themselves.
        self.peaks[meter * 2 + side].fetch_max(value.to_bits(), Relaxed);
    }
    /// How far a compressor or limiter is lowering the level, in dB.
    pub fn reduction(&self, unit: usize) -> f32 {
        self.reduction.get(unit).map_or(0.0, |r| f32::from_bits(r.load(Relaxed)))
    }
    /// The latest output, oldest first, for spectrum and scope displays.
    pub fn scope(&self, count: usize) -> Vec<[f32; 2]> {
        let count = count.min(SCOPE);
        let end = self.scope_at.load(Relaxed) + SCOPE - count;
        (0..count).map(|i| [0, 1].map(|s| f32::from_bits(self.scope[((end + i) % SCOPE) * 2 + s].load(Relaxed)))).collect()
    }
}

#[derive(Clone, Copy)]
struct Active {
    start: i64,
    end: i64,
    unit: u32,
    pitch: u8,
    id: u32,
    curves: (u32, u32),
    /// Where its pitch was last sent to, and how loud.
    bend: (f32, f32),
}

impl Active {
    fn of(n: &NotePlan) -> Self {
        Self { start: n.start, end: n.end, unit: n.unit, pitch: n.pitch, id: n.id, curves: n.curves, bend: (0.0, 1.0) }
    }
    /// Says where the pitch is during the next `n` samples.
    fn bend(&mut self, u: &mut dyn Unit, curves: &[Moving], now: i64, n: usize) {
        let Some(own) = curves.get(self.curves.0 as usize..self.curves.1 as usize).filter(|c| !c.is_empty()) else { return };
        let mut at = (self.start - now).max(0) as usize;
        while at < n {
            let t = now + at as i64;
            let m = &own[own.partition_point(|m| m.start <= t).max(1) - 1];
            let x = (t - m.start) as f32;
            let (by, gain) = (m.curve.at(x), crate::gain(m.curve.level(x)));
            if (by - self.bend.0).abs() > 1e-3 || (gain - self.bend.1).abs() > 2e-3 {
                self.bend = (by, gain);
                u.event(at, Event::Bend { id: self.id, by, gain });
            }
            at = (at / BEND + 1) * BEND;
        }
    }
}

/// Samples between two pitches of a note that moves.
const BEND: usize = 64;

pub struct Mixer {
    rate: f32,
    units: Vec<Option<Box<dyn Unit>>>,
    plan: Option<Box<Plan>>,
    playing: bool,
    position: i64,
    /// The next note to start.
    next: usize,
    active: Vec<Active>,
    /// Playing starts here: notes that began earlier and still last are to start too.
    catch_up: bool,
    buffers: Vec<[[f32; BLOCK]; 2]>,
    scratch: [[f32; BLOCK]; 2],
    dry: [[f32; BLOCK]; 2],
    /// The song has ended here, and only rings on.
    finished: Option<i64>,
    /// Stop some time after the last clip. Off when writing files.
    pub stop_at_end: bool,
    pub shared: Arc<Shared>,
}

impl Mixer {
    pub fn new(rate: u32) -> Self {
        Self {
            rate: rate as f32,
            units: (0..SLOTS).map(|_| None).collect(),
            plan: None,
            playing: false,
            position: 0,
            next: 0,
            active: Vec::with_capacity(ACTIVE),
            catch_up: true,
            buffers: vec![[[0.0; BLOCK]; 2]; SLOTS / 2],
            scratch: [[0.0; BLOCK]; 2],
            dry: [[0.0; BLOCK]; 2],
            finished: None,
            stop_at_end: true,
            shared: Arc::default(),
        }
    }

    /// Switches to a new plan without a gap. The old one comes back, to be dropped elsewhere.
    pub fn swap(&mut self, mut new: Box<Plan>) -> Option<Box<Plan>> {
        for &slot in &new.gone {
            if let Some(u) = self.units[slot].take() {
                new.trash.push(u);
            }
        }
        for (slot, unit) in &mut new.fresh {
            self.units[*slot] = unit.take();
        }
        for (slot, spec) in &mut new.specs {
            if let Some(u) = &mut self.units[*slot] {
                u.configure(spec);
            }
        }
        let mut old = self.plan.take();
        if let Some(old) = &mut old {
            // Levels glide on from where they were, and delays keep what is inside them.
            for c in &mut new.channels {
                if let Some(o) = old.channels.iter_mut().find(|o| o.id == c.id) {
                    c.now = o.now;
                    if o.delay.len() == c.delay.len() {
                        std::mem::swap(&mut o.delay, &mut c.delay);
                    }
                }
            }
            if new.stage.is_none() && !new.unstage { new.stage = old.stage.take() }
            else if let (Some(s), Some(o)) = (&mut new.stage, &old.stage) { s.follow(o) }
            for l in &mut new.layers {
                if let Some(o) = old.layers.iter().find(|o| o.id == l.id) { l.now = o.now }
            }
            for t in &mut new.tracks {
                let Some(o) = old.tracks.iter_mut().find(|o| o.id == t.id) else { continue };
                t.now = o.now;
                t.swell.1 = o.swell.1;
                for e in &mut t.edges {
                    if let Some(o) = o.edges.iter_mut().find(|o| o.to_id == e.to_id) {
                        e.now = o.now;
                        if o.delay.len() == e.delay.len() {
                            std::mem::swap(&mut o.delay, &mut e.delay);
                        }
                    }
                }
                for f in &mut t.effects {
                    if let Some(o) = o.effects.iter_mut().find(|o| o.id == f.id) {
                        f.now = o.now;
                        if o.dry.len() == f.dry.len() {
                            std::mem::swap(&mut o.dry, &mut f.dry);
                        }
                    }
                }
            }
        }
        // Notes that sound go on moving, if the new plan still has them.
        for a in &mut self.active {
            let from = new.notes.partition_point(|n| n.start < a.start);
            a.curves = new.notes[from..].iter().take_while(|n| n.start == a.start).find(|n| n.unit == a.unit && n.pitch == a.pitch).map_or((0, 0), |n| n.curves);
        }
        self.next = new.notes.partition_point(|n| n.start < self.position);
        self.plan = Some(new);
        old
    }

    pub fn play(&mut self) {
        self.playing = true;
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.catch_up = true;
        self.release(0);
    }

    /// Ends every note and starts nothing new. Kept sounds hold their own ending, so they go on.
    pub(crate) fn finish(&mut self) {
        if self.finished.is_none() {
            self.finished = Some(self.position);
            self.release(0);
        }
    }

    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn position(&self) -> i64 {
        self.position
    }

    pub fn seek(&mut self, sample: i64) {
        self.release(0);
        self.position = sample.max(0);
        self.catch_up = true;
        self.next = self.plan.as_ref().map_or(0, |p| p.notes.partition_point(|n| n.start < self.position));
    }

    /// Sends something straight to an instrument, such as a key played by hand.
    pub fn event(&mut self, unit: usize, event: Event) {
        if let Some(Some(u)) = self.units.get_mut(unit) {
            u.event(0, event);
        }
    }

    fn release(&mut self, offset: usize) {
        for a in self.active.drain(..) {
            if let Some(Some(u)) = self.units.get_mut(a.unit as usize) {
                u.event(offset, Event::Off { pitch: a.pitch, id: a.id });
            }
        }
    }

    /// Fills both sides with the next piece of sound, of any length.
    pub fn process(&mut self, left: &mut [f32], right: &mut [f32]) {
        let mut at = 0;
        while at < left.len() {
            let mut n = (left.len() - at).min(BLOCK);
            if let (true, Some((from, to))) = (self.playing, self.plan.as_ref().and_then(|p| p.loop_range)) {
                if self.position == to {
                    self.seek(from);
                }
                if self.position < to {
                    n = n.min((to - self.position) as usize);
                }
            }
            self.block(n);
            let master = self.master();
            left[at..at + n].copy_from_slice(&master[0][..n]);
            right[at..at + n].copy_from_slice(&master[1][..n]);
            let watch = self.shared.watch.load(Relaxed);
            let seen = self.plan.as_ref().and_then(|p| p.tracks.iter().position(|t| t.meter == watch)).map_or(self.master(), |i| &self.buffers[i]);
            let mut w = self.shared.scope_at.load(Relaxed);
            for i in 0..n {
                self.shared.scope[w * 2].store(seen[0][i].to_bits(), Relaxed);
                self.shared.scope[w * 2 + 1].store(seen[1][i].to_bits(), Relaxed);
                w = (w + 1) % SCOPE;
            }
            self.shared.scope_at.store(w, Relaxed);
            at += n;
        }
        self.shared.position.store(self.position, Relaxed);
        self.shared.playing.store(self.playing, Relaxed);
    }

    fn master(&self) -> &[[f32; BLOCK]; 2] {
        let last = self.plan.as_ref().map_or(0, |p| p.tracks.len().saturating_sub(1));
        &self.buffers[last]
    }

    /// The last block of one mixer track, after its fader. Used to write tracks separately.
    pub(crate) fn track(&self, id: kanade_core::Id) -> Option<&[[f32; BLOCK]; 2]> {
        self.plan.as_ref()?.tracks.iter().position(|t| t.id == id).map(|i| &self.buffers[i])
    }

    pub(crate) fn block(&mut self, n: usize) {
        let Some(mut plan) = self.plan.take() else {
            self.buffers[0] = [[0.0; BLOCK]; 2];
            return;
        };
        let end = self.position + n as i64;
        // After the end, time stands still for everything that follows it.
        let place = self.finished.unwrap_or(self.position);
        let going = self.playing && self.finished.is_none();
        let beat = plan.clock.beat(place as f64 / self.rate as f64);
        let context = Context { rate: self.rate, playing: going, bpm: plan.clock.bpm_at(beat), beat, sample: place, beats_per_bar: plan.beats_per_bar };
        let tracks = plan.tracks.len().min(self.buffers.len());
        for b in &mut self.buffers[..tracks] {
            b[0][..n].fill(0.0);
            b[1][..n].fill(0.0);
        }
        if going {
            self.notes(&plan, end);
        }
        // Levels glide towards their value at the end of the block, so they are always on time.
        self.automate(&mut plan, if going { end } else { place });

        if let Some(s) = &mut plan.stage && s.step(n, self.position, going) { self.stop(); }
        for l in &mut plan.layers {
            let (from, to) = plan.stage.as_ref().and_then(|s| s.level(l.id)).unwrap_or((l.now, l.target));
            (l.from, l.step) = (from, (to - from) / n as f32);
            l.now = to;
        }

        for c in &mut plan.channels {
            let Some(Some(unit)) = self.units.get_mut(c.unit) else { continue };
            let [l, r] = &mut self.scratch;
            // Some instruments listen too, and must not hear what another one just played.
            l[..n].fill(0.0);
            r[..n].fill(0.0);
            unit.process(&mut l[..n], &mut r[..n], &context);
            if let Some(out) = self.buffers.get_mut(c.track) {
                mix(&self.scratch, out, n, &mut c.now, c.target, &mut c.delay);
            }
        }
        if self.playing {
            for a in plan.audio.iter().filter(|a| a.start < end && a.end > self.position && (going || a.kept)) {
                if let Some(out) = self.buffers.get_mut(a.track) {
                    recording(a, out, self.position, n);
                }
            }
        }
        for i in 0..tracks {
            let t = &mut plan.tracks[i];
            let (before, after) = self.buffers.split_at_mut(i + 1);
            let own = &mut before[i];
            for f in t.effects.iter_mut().filter(|f| f.enabled) {
                let Some(Some(unit)) = self.units.get_mut(f.unit) else { continue };
                let blend = f.mix < 1.0 || f.now < 1.0;
                if blend || !f.dry.is_empty() {
                    for k in 0..n {
                        [self.dry[0][k], self.dry[1][k]] = f.dry.next([own[0][k], own[1][k]]);
                    }
                }
                let [l, r] = &mut *own;
                unit.process(&mut l[..n], &mut r[..n], &context);
                self.shared.reduction[f.unit].store(unit.reduction().to_bits(), Relaxed);
                if blend {
                    let step = (f.mix - f.now) / n as f32;
                    for k in 0..n {
                        f.now += step;
                        for side in 0..2 {
                            own[side][k] = self.dry[side][k] + (own[side][k] - self.dry[side][k]) * f.now;
                        }
                    }
                    f.now = f.mix;
                }
            }
            let layer = t.layer.map_or((1.0, 0.0), |l| { let l = &plan.layers[l]; (l.from, l.step) });
            let (from, to) = (layer.0 * t.swell.1, (layer.0 + layer.1 * n as f32) * t.swell.0);
            let layer = (from, (to - from) / n as f32);
            t.swell.1 = t.swell.0;
            for side in 0..2 {
                let step = (t.target[side] - t.now[side]) / n as f32;
                let mut whole = layer.0;
                let mut peak = 0f32;
                for x in &mut own[side][..n] {
                    t.now[side] += step;
                    whole += layer.1;
                    *x *= t.now[side] * whole;
                    // One broken number would silence everything after it.
                    if !x.is_finite() {
                        *x = 0.0;
                    }
                    peak = peak.max(x.abs());
                }
                t.now[side] = t.target[side];
                self.shared.peak(t.meter, side, peak);
            }
            for e in &mut t.edges {
                if let Some(out) = after.get_mut(e.to - i - 1) {
                    let mut now = [e.now; 2];
                    mix(own, out, n, &mut now, [e.target; 2], &mut e.delay);
                    e.now = e.target;
                }
            }
        }
        if self.playing {
            self.position = end;
            if let Some(s) = &mut plan.stage {
                s.passed(end);
                self.shared.staged.store(s.played, Relaxed);
            }
            // A few seconds for the last notes to fade.
            if self.stop_at_end && plan.loop_range.is_none_or(|l| self.position > l.1) && self.position > plan.end + (self.rate * 4.0) as i64 {
                self.playing = false;
            }
        }
        self.plan = Some(plan);
    }

    fn notes(&mut self, plan: &Plan, end: i64) {
        let (units, start) = (&mut self.units, self.position);
        self.active.retain(|a| {
            if a.end < end
                && let Some(Some(u)) = units.get_mut(a.unit as usize) {
                    u.event((a.end - start).max(0) as usize, Event::Off { pitch: a.pitch, id: a.id });
                }
            a.end >= end
        });
        if std::mem::take(&mut self.catch_up) {
            let least = start + (self.rate * 0.05) as i64;
            for n in plan.notes[..self.next.min(plan.notes.len())].iter().filter(|n| n.start < start && n.end > least) {
                if self.active.len() == ACTIVE {
                    break;
                }
                let Some(Some(u)) = units.get_mut(n.unit as usize) else { continue };
                u.event(0, Event::On { pitch: n.pitch, velocity: n.velocity, id: n.id, bends: n.curves.0 < n.curves.1 });
                self.active.push(Active::of(n));
            }
        }
        while let Some(n) = plan.notes.get(self.next).filter(|n| n.start < end) {
            self.next += 1;
            let Some(Some(u)) = units.get_mut(n.unit as usize) else { continue };
            u.event((n.start - start).max(0) as usize, Event::On { pitch: n.pitch, velocity: n.velocity, id: n.id, bends: n.curves.0 < n.curves.1 });
            if n.end < end || self.active.len() == ACTIVE {
                u.event((n.end - start).clamp(0, BLOCK as i64 - 1) as usize, Event::Off { pitch: n.pitch, id: n.id });
            } else {
                self.active.push(Active::of(n));
            }
        }
        for a in self.active.iter_mut().filter(|a| a.curves.0 < a.curves.1) {
            if let Some(Some(u)) = units.get_mut(a.unit as usize) { a.bend(&mut **u, &plan.curves, start, (end - start) as usize) }
        }
    }

    fn automate(&mut self, plan: &mut Plan, now: i64) {
        for a in &mut plan.automation {
            let i = a.points.partition_point(|p| p.0 <= now);
            let value = match (i.checked_sub(1).map(|i| a.points[i]), a.points.get(i)) {
                (Some(x), Some(y)) => x.1 + (y.1 - x.1) * ((now - x.0) as f32 / (y.0 - x.0) as f32),
                (Some(x), None) => x.1,
                (None, Some(y)) => y.1,
                (None, None) => continue,
            };
            if value == a.last {
                continue;
            }
            a.last = value;
            // Changing one of level and pan keeps the other.
            let level = |t: [f32; 2]| t[0].max(t[1]);
            let pan = |t: [f32; 2]| if t[0] >= t[1] { if t[0] > 0.0 { t[1] / t[0] - 1.0 } else { 0.0 } } else { 1.0 - t[0] / t[1] };
            match a.target {
                AutoTarget::TrackGain(i) => plan.tracks[i].target = balance(gain(value), pan(plan.tracks[i].target)),
                AutoTarget::Swell(i) => plan.tracks[i].swell.0 = gain(value),
                AutoTarget::TrackPan(i) => plan.tracks[i].target = balance(level(plan.tracks[i].target), value),
                AutoTarget::Layer(i) => plan.layers[i].target = gain(value),
                AutoTarget::Edge(i, e) => plan.tracks[i].edges[e].target = gain(value),
                AutoTarget::Mix(i, e) => plan.tracks[i].effects[e].mix = value.clamp(0.0, 1.0),
                AutoTarget::Param(slot, id) => {
                    if let Some(Some(u)) = self.units.get_mut(slot) {
                        u.event(0, Event::Param { id, value });
                    }
                }
            }
        }
    }
}

/// Adds one buffer to another, gliding to the wanted level.
fn mix(from: &[[f32; BLOCK]; 2], to: &mut [[f32; BLOCK]; 2], n: usize, now: &mut [f32; 2], target: [f32; 2], delay: &mut crate::dsp::DelayLine) {
    if *now == [0.0; 2] && target == [0.0; 2] && delay.is_empty() {
        return;
    }
    let step = [0, 1].map(|s| (target[s] - now[s]) / n as f32);
    for k in 0..n {
        let x = delay.next([from[0][k], from[1][k]]);
        for s in 0..2 {
            now[s] += step[s];
            to[s][k] += x[s] * now[s];
        }
    }
    *now = target;
}

/// Adds the part of a recording that falls into this block.
fn recording(a: &crate::plan::AudioPlan, out: &mut [[f32; BLOCK]; 2], position: i64, n: usize) {
    let s: &Sample = &a.sample;
    let first = (a.start - position).max(0) as usize;
    let last = ((a.end - position).min(n as i64)).max(0) as usize;
    let (fade_in, fade_out) = (a.fade_in, a.fade_out);
    for k in first..last {
        let t = position + k as i64;
        let x = a.offset + (t - a.start) as f64 * a.step;
        let i = x as usize;
        if i >= s.len() {
            break;
        }
        let f = (x - i as f64) as f32;
        let g = a.gain * (((t - a.start) as f32 + 1.0) / fade_in).min(1.0) * ((a.end - t) as f32 / fade_out).min(1.0);
        for (side, data) in [&s.left, &s.right].into_iter().enumerate() {
            let v = if f == 0.0 {
                data[i]
            } else {
                let at = |i: usize| data.get(i).copied().unwrap_or(0.0);
                crate::dsp::cubic(if i > 0 { data[i - 1] } else { 0.0 }, data[i], at(i + 1), at(i + 2), f)
            };
            out[side][k] += v * g;
        }
    }
}
