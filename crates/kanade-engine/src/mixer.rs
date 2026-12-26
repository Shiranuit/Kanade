//! The audio thread's side: plays a plan block by block without ever waiting.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicUsize, Ordering::Relaxed};

use crate::crew::{Crew, Jobs};
use crate::gain;
use crate::plan::{AudioPlan, AutoTarget, LayerPlan, Moving, NotePlan, Plan, SLOTS, StandPlan, TRACKS, TrackPlan, balance};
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

/// What gives no more than this has fallen silent: -140 dB.
const SILENCE: f32 = 1e-7;

/// For how many samples an effect has had nothing to do, and how many of them it slept.
#[derive(Clone, Copy, Default)]
struct Rest {
    quiet: usize,
    slept: usize,
}

pub struct Mixer {
    rate: f32,
    units: Vec<Option<Box<dyn Unit>>>,
    /// One for each unit.
    rests: Vec<Rest>,
    plan: Option<Box<Plan>>,
    playing: bool,
    position: i64,
    /// The next note to start.
    next: usize,
    active: Vec<Active>,
    /// Playing starts here: notes that began earlier and still last are to start too.
    catch_up: bool,
    buffers: Vec<[[f32; BLOCK]; 2]>,
    /// Others that play tracks too, and how many cores may be busy at once.
    crew: Option<Crew>,
    cores: usize,
    /// How often the loop has begun again since playing began or jumped.
    turns: i64,
    /// Where it jumped from, and how many samples ago. Kept sounds fade over.
    jump: Option<(i64, usize)>,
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
            rests: vec![Rest::default(); SLOTS],
            plan: None,
            playing: false,
            position: 0,
            next: 0,
            active: Vec::with_capacity(ACTIVE),
            catch_up: true,
            buffers: vec![[[0.0; BLOCK]; 2]; TRACKS],
            crew: None,
            cores: 1,
            turns: 0,
            jump: None,
            finished: None,
            stop_at_end: true,
            shared: Arc::default(),
        }
    }

    /// Lets so many processor cores play at once; the sound stays the same. `live` for sound that must be on time.
    /// Starts threads when more are needed than ever before, so not for the audio thread.
    pub fn set_cores(&mut self, cores: usize, live: bool) {
        self.cores = cores.clamp(1, 64);
        if self.cores - 1 > self.crew.as_ref().map_or(0, |c| c.helpers()) { self.crew = Some(Crew::new(self.cores - 1, TRACKS, live)) }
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
            // Moves on from where it would be had it played all along, as it did when the kept sound was made.
            if let Some(u) = &mut self.units[*slot] { u.rest(self.position.max(0) as usize) }
            self.rests[*slot] = Rest::default();
        }
        for (slot, spec) in &mut new.specs {
            if let Some(u) = &mut self.units[*slot] {
                u.configure(spec);
                self.rests[*slot].quiet = 0;
            }
        }
        // Units of instruments that begin to play again.
        let mut woken = [0u64; SLOTS / 64];
        let mut old = self.plan.take();
        if let Some(old) = &mut old {
            // Levels glide on from where they were, and delays keep what is inside them.
            if new.stage.is_none() && !new.unstage { new.stage = old.stage.take() }
            else if let (Some(s), Some(o)) = (&mut new.stage, &old.stage) { s.follow(o) }
            for l in &mut new.layers {
                if let Some(o) = old.layers.iter().find(|o| o.id == l.id) { l.now = o.now }
            }
            for t in &mut new.tracks {
                let Some(o) = old.tracks.iter_mut().find(|o| o.id == t.id) else { continue };
                t.now = o.now;
                t.swell.1 = o.swell.1;
                match (&mut t.stand, &o.stand) {
                    (Some(s), Some(o)) => (s.now, s.going, s.open.0) = (o.now, o.going, o.open.0),
                    (Some(s), None) => (s.now, s.going) = (0.0, if self.playing { 1.0 } else { 0.0 }),
                    _ => {}
                }
                if let Some(c) = &t.channel && t.own && !o.own { woken[c.unit.min(SLOTS - 1) / 64] |= 1 << (c.unit % 64) }
                if let Some(c) = &o.channel && !t.own && let Some(Some(u)) = self.units.get_mut(c.unit) { u.event(0, Event::AllOff) }
                if let (Some(c), Some(o)) = (&mut t.channel, &mut o.channel) {
                    c.now = o.now;
                    if o.delay.len() == c.delay.len() { std::mem::swap(&mut o.delay, &mut c.delay) }
                }
                for e in &mut t.inputs {
                    if let Some(o) = o.inputs.iter_mut().find(|o| o.from_id == e.from_id) {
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
        self.active.retain(|a| new.awake.get(a.unit as usize).is_some_and(|x| *x));
        // Notes that sound go on moving, if the new plan still has them.
        for a in &mut self.active {
            let from = new.notes.partition_point(|n| n.start < a.start);
            a.curves = new.notes[from..].iter().take_while(|n| n.start == a.start).find(|n| n.unit == a.unit && n.pitch == a.pitch).map_or((0, 0), |n| n.curves);
        }
        self.next = new.notes.partition_point(|n| n.start < self.position);
        // What should sound now on a track that rested begins at once.
        if self.playing && !self.catch_up && woken.iter().any(|x| *x != 0) {
            let least = self.position + (self.rate * 0.05) as i64;
            for n in new.notes[..self.next].iter().filter(|n| n.end > least && woken[n.unit as usize / 64] >> (n.unit % 64) & 1 == 1) {
                if self.active.len() == ACTIVE { break }
                let Some(Some(u)) = self.units.get_mut(n.unit as usize) else { continue };
                u.event(0, Event::On { pitch: n.pitch, velocity: n.velocity, id: n.id, bends: n.curves.0 < n.curves.1 });
                self.active.push(Active::of(n));
            }
        }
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

    /// What drifts by itself drifts on for so long, as if the song had been played until there.
    pub(crate) fn drift(&mut self, samples: usize) {
        self.units.iter_mut().flatten().for_each(|u| u.rest(samples));
    }

    pub fn seek(&mut self, sample: i64) {
        self.release(0);
        self.jump = Some((self.position, 0));
        self.turns = 0;
        self.position = sample.max(0);
        self.catch_up = true;
        self.next = self.plan.as_ref().map_or(0, |p| p.notes.partition_point(|n| n.start < self.position));
    }

    /// Sends something straight to an instrument, such as a key played by hand.
    pub fn event(&mut self, unit: usize, event: Event) {
        if let Some(Some(u)) = self.units.get_mut(unit) {
            self.rests[unit].quiet = 0;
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
                    let turns = self.turns;
                    self.seek(from);
                    self.turns = turns + 1;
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

        let round = Round { tracks: plan.tracks.as_mut_ptr(), count: tracks, buffers: self.buffers.as_mut_ptr(), units: self.units.as_mut_ptr(), rests: self.rests.as_mut_ptr(), layers: &plan.layers, audio: &plan.audio, shared: &self.shared, context, n, position: self.position, end, playing: self.playing, going, turns: self.turns, jump: self.jump };
        match &mut self.crew {
            Some(crew) if self.cores > 1 => crew.run(&round, self.cores - 1, n as f32 / self.rate),
            // SAFETY: one after the other, and each only hears earlier ones.
            _ => for i in 0..tracks { unsafe { round.run(i) } },
        }
        self.jump = self.jump.map(|(from, ago)| (from + if self.playing { n as i64 } else { 0 }, ago + n)).filter(|j| j.1 < BLOCK);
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
                AutoTarget::Input(i, e) => plan.tracks[i].inputs[e].target = gain(value),
                AutoTarget::Mix(i, e) => plan.tracks[i].effects[e].mix = value.clamp(0.0, 1.0),
                AutoTarget::Param(slot, id) => {
                    if let Some(Some(u)) = self.units.get_mut(slot) {
                        self.rests[slot].quiet = 0;
                        u.event(0, Event::Param { id, value });
                    }
                }
            }
        }
    }
}

/// One block of all tracks, ready to be played by several threads.
struct Round<'a> {
    tracks: *mut TrackPlan,
    count: usize,
    buffers: *mut [[f32; BLOCK]; 2],
    units: *mut Option<Box<dyn Unit>>,
    rests: *mut Rest,
    layers: &'a [LayerPlan],
    audio: &'a [AudioPlan],
    shared: &'a Shared,
    context: Context,
    n: usize,
    position: i64,
    end: i64,
    playing: bool,
    going: bool,
    turns: i64,
    jump: Option<(i64, usize)>,
}

// SAFETY: a track changes only itself, its own buffer and its own units, and reads only the buffers of tracks that are done.
unsafe impl Sync for Round<'_> {}

impl Jobs for Round<'_> {
    fn count(&self) -> usize {
        self.count
    }
    fn waits(&self, i: usize) -> usize {
        // SAFETY: asked before anything runs.
        unsafe { (&(*self.tracks.add(i)).inputs).len() }
    }
    fn then(&self, i: usize) -> &[usize] {
        // SAFETY: asked by whoever has just run this track, and nobody else touches it.
        unsafe { &(*self.tracks.add(i)).then }
    }
    unsafe fn run(&self, i: usize) {
        // SAFETY: no two tracks share a unit, as each belongs to one instrument or effect. See above for the rest.
        let (t, own) = unsafe { (&mut *self.tracks.add(i), &mut *self.buffers.add(i)) };
        let n = self.n;
        own[0][..n].fill(0.0);
        own[1][..n].fill(0.0);
        if t.own { self.own(t, own) }
        if let Some(s) = &mut t.stand {
            // How it swells is in the kept sound already.
            let (from, step) = (t.swell.1, (t.swell.0 - t.swell.1) / n as f32);
            stand(s, own, self, |i| from + step * (i + 1) as f32);
            t.swell.1 = t.swell.0;
        }
        let swell = if t.stand.is_some() { (1.0, 1.0) } else { t.swell };
        let layer = t.layer.map_or((1.0, 0.0), |l| { let l = &self.layers[l]; (l.from, l.step) });
        let (from, to) = (layer.0 * swell.1, (layer.0 + layer.1 * n as f32) * swell.0);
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
                if !x.is_finite() { *x = 0.0 }
                peak = peak.max(x.abs());
            }
            t.now[side] = t.target[side];
            self.shared.peak(t.meter, side, peak);
        }
    }
}

impl Round<'_> {
    /// Plays the instrument, the recordings and the effects of a track.
    fn own(&self, t: &mut TrackPlan, own: &mut [[f32; BLOCK]; 2]) {
        // SAFETY: called for a track by whoever runs it.
        let unit = |slot: usize| if slot < SLOTS { unsafe { (*self.units.add(slot)).as_mut() } } else { None };
        let (n, context) = (self.n, &self.context);
        if let Some(c) = &mut t.channel && let Some(unit) = unit(c.unit) {
            // Some instruments listen too, and must not hear what another one just played.
            let mut made = [[0.0; BLOCK]; 2];
            let [l, r] = &mut made;
            unit.process(&mut l[..n], &mut r[..n], context);
            mix(&made, own, n, &mut c.now, c.target, &mut c.delay);
        }
        if self.playing {
            for a in self.audio[t.audio.clone()].iter().filter(|a| a.start < self.end && a.end > self.position && (self.going || a.kept)) { recording(a, own, self.position, n) }
        }
        for e in &mut t.inputs {
            // SAFETY: this track waited for that one.
            let from = unsafe { &*self.buffers.add(e.from) };
            let mut now = [e.now; 2];
            mix(from, own, n, &mut now, [e.target; 2], &mut e.delay);
            e.now = e.target;
        }
        for f in t.effects.iter_mut().filter(|f| f.enabled) {
            let Some(unit) = unit(f.unit) else { continue };
            // SAFETY: as with the unit it belongs to.
            let rest = unsafe { &mut *self.rests.add(f.unit) };
            let still = own.iter().all(|x| x[..n].iter().all(|x| *x == 0.0));
            if still && unit.memory().is_some_and(|m| rest.quiet >= m.max(f.dry.len())) {
                unit.rest(n);
                rest.slept += n;
                f.now = f.mix;
                continue;
            }
            rest.slept = 0;
            let blend = f.mix < 1.0 || f.now < 1.0;
            let mut dry = [[0.0; BLOCK]; 2];
            if blend || !f.dry.is_empty() {
                for k in 0..n { [dry[0][k], dry[1][k]] = f.dry.next([own[0][k], own[1][k]]) }
            }
            let [l, r] = &mut *own;
            unit.process(&mut l[..n], &mut r[..n], context);
            rest.quiet = if still && l[..n].iter().chain(&r[..n]).all(|x| x.abs() < SILENCE) { rest.quiet + n } else { 0 };
            self.shared.reduction[f.unit].store(unit.reduction().to_bits(), Relaxed);
            if blend {
                let step = (f.mix - f.now) / n as f32;
                for k in 0..n {
                    f.now += step;
                    for side in 0..2 { own[side][k] = dry[side][k] + (own[side][k] - dry[side][k]) * f.now }
                }
                f.now = f.mix;
            }
        }
    }
}

/// Fades between what a track plays itself and its kept sound.
fn stand(s: &mut StandPlan, own: &mut [[f32; BLOCK]; 2], b: &Round, swell: impl Fn(usize) -> f32) {
    let n = b.n;
    let glide = |now: f32, to: f32, samples: f32| now + (to - now).clamp(-(n as f32) / samples, n as f32 / samples);
    // Over 20 ms from one to the other; nearly at once when the song stops.
    let share = (s.now, glide(s.now, s.target, b.context.rate * 0.02));
    let going = (s.going, glide(s.going, if b.playing { 1.0 } else { 0.0 }, BLOCK as f32));
    let open = (s.open.0, glide(s.open.0, s.open.1, BLOCK as f32));
    (s.now, s.going, s.open.0) = (share.1, going.1, open.1);
    let at = |x: (f32, f32), i: usize| x.0 + (x.1 - x.0) * (i + 1) as f32 / n as f32;
    for x in own.iter_mut() { for (i, x) in x[..n].iter_mut().enumerate() { *x *= swell(i) * (1.0 - at(share, i)) } }
    if share.0.max(share.1) == 0.0 || going.0.max(going.1) == 0.0 || open.0.max(open.1) == 0.0 { return }
    let level = |i: usize| at(share, i) * at(going, i) * at(open, i);
    // From the second round of a loop on, the sound of the loop alone, with what still rings of the rounds before.
    if let Some((r, (from, to))) = s.round.as_ref().filter(|_| b.turns > 0).and_then(|r| Some((r, r.round.filter(|l| b.position < l.1)?))) {
        for turn in 0..=b.turns.min(crate::reel::TURNS) { r.reel.add(b.position - from - r.start + turn * (to - from), own, n, level) }
        return;
    }
    let Some(w) = &s.whole else { return };
    match b.jump {
        None => w.reel.add(b.position - w.start, own, n, level),
        Some((before, ago)) => {
            let new = |i: usize| ((ago + i + 1) as f32 / BLOCK as f32).min(1.0);
            w.reel.add(b.position - w.start, own, n, |i| level(i) * new(i));
            w.reel.add(before - w.start, own, n, |i| level(i) * (1.0 - new(i)));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{Builder, NoPlugins};
    use kanade_core::*;

    /// Two notes with a long silence between them: every effect falls asleep there, and nobody hears it.
    #[test]
    fn rest_is_not_heard() {
        for kind in ["eq", "compressor", "limiter", "reverb", "delay", "saturator", "chorus", "stereo"] {
            let mut p = Project { tempo: vec![TempoPoint { beat: 0.0, bpm: 60.0 }], ..Default::default() };
            let t = p.add_instrument("Synth", Instrument::Synth(Synth::default()));
            p.add_effect(t, EffectKind::preset(kind).unwrap(), None).unwrap();
            let q = p.add_pattern("Two", 24.0);
            Arc::make_mut(&mut p.patterns[0]).notes = [0.0, 23.0].map(|s| Note::new(s, 0.5, 60, 100)).to_vec();
            p.add_clip(t, 0.0, 24.0, Content::Pattern { pattern: q }).unwrap();
            let play = |restless: bool| {
                let mut m = Mixer::new(48000);
                m.swap(Builder::new(48000, Box::new(NoPlugins), true).plan(&p));
                m.play();
                let (mut sound, mut slept) = (vec![], 0);
                for _ in 0..24 * 48000 / BLOCK {
                    if restless { m.rests.iter_mut().for_each(|r| r.quiet = 0) }
                    m.block(BLOCK);
                    slept = m.rests.iter().map(|r| r.slept).max().unwrap().max(slept);
                    sound.extend_from_slice(&m.master()[0]);
                }
                (sound, slept)
            };
            let ((a, slept), (b, never)) = (play(false), play(true));
            assert!(slept > 48000 && never == 0, "{kind} slept {slept} samples");
            let late = 23 * 48000;
            assert!(b[late..].iter().any(|x| x.abs() > 0.01), "{kind} is silent");
            let apart = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
            assert!(apart < 1e-5, "{kind} differs by {apart}");
        }
    }
}
