//! Shows what the nodes of a patch give, while it plays. The audio thread only writes when somebody looks.

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, AtomicU32, AtomicUsize, Ordering::Relaxed};

/// Samples kept for the close look, and pieces of [`STEP`] samples for the last seconds.
pub const CLOSE: usize = 2048;
pub const FAR: usize = 256;
pub const STEP: usize = 512;

/// What one node gives.
#[derive(Debug, Clone, Default)]
pub struct Trace {
    /// The latest samples, oldest first.
    pub close: Vec<f32>,
    /// The lowest and highest value of each stretch of the last seconds, oldest first.
    pub far: Vec<(f32, f32)>,
}

pub struct Scope {
    nodes: usize,
    always: bool,
    /// Pieces of sound that are still to be written down.
    left: AtomicI32,
    count: AtomicUsize,
    close: Vec<AtomicU32>,
    far: Vec<[AtomicU32; 2]>,
}

impl std::fmt::Debug for Scope {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Scope of {}", self.nodes)
    }
}

impl Scope {
    pub fn nodes(&self) -> usize {
        self.nodes
    }
    pub fn new(nodes: usize, always: bool) -> Arc<Self> {
        Arc::new(Self { nodes, always, left: AtomicI32::new(0), count: AtomicUsize::new(0), close: (0..nodes * CLOSE).map(|_| AtomicU32::new(0)).collect(), far: (0..nodes * FAR).map(|_| Default::default()).collect() })
    }
    /// For where nobody looks.
    pub fn none() -> Arc<Self> {
        Self::new(0, false)
    }
    /// Asks for the next second or two. To be repeated as long as somebody looks.
    pub fn want(&self) {
        self.left.store(3000, Relaxed);
    }
    pub(crate) fn wanted(&self) -> bool {
        self.nodes > 0 && (self.always || self.left.load(Relaxed) > 0)
    }
    /// How many samples were written so far. It stands still while nothing sounds.
    pub fn count(&self) -> usize {
        self.count.load(Relaxed)
    }
    pub(crate) fn write(&self, b: usize, x: &[f32], other: Option<&[f32]>) {
        if b >= self.nodes { return }
        let at = self.count.load(Relaxed);
        let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
        for (i, v) in x.iter().enumerate() {
            let v = other.map_or(*v, |o| (v + o[i]) * 0.5);
            self.close[b * CLOSE + (at + i) % CLOSE].store(v.to_bits(), Relaxed);
            low = low.min(v);
            high = high.max(v);
        }
        let far = &self.far[b * FAR + at / STEP % FAR];
        if at % STEP != 0 { (low, high) = (low.min(f32::from_bits(far[0].load(Relaxed))), high.max(f32::from_bits(far[1].load(Relaxed)))) }
        far[0].store(low.to_bits(), Relaxed);
        far[1].store(high.to_bits(), Relaxed);
    }
    pub(crate) fn step(&self, n: usize) {
        // Pieces end where a stretch does only if they are of full length. What crosses over counts for the next one.
        self.count.fetch_add(n, Relaxed);
        self.left.fetch_sub(1, Relaxed);
    }
    pub fn read(&self, b: usize) -> Trace {
        if b >= self.nodes { return Trace::default() }
        let at = self.count();
        let close = (0..CLOSE.min(at)).rev().map(|i| f32::from_bits(self.close[b * CLOSE + (at - 1 - i) % CLOSE].load(Relaxed))).collect();
        let whole = at.div_ceil(STEP);
        let far = (0..FAR.min(whole)).rev().map(|i| { let f = &self.far[b * FAR + (whole - 1 - i) % FAR]; (f32::from_bits(f[0].load(Relaxed)), f32::from_bits(f[1].load(Relaxed))) }).collect();
        Trace { close, far }
    }
}

impl Trace {
    /// Moves too slowly for a close look: envelopes and the like.
    pub fn slow(&self) -> bool {
        let x = &self.close;
        let (low, high) = x.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |m, v| (m.0.min(*v), m.1.max(*v)));
        if high - low < 1e-6 { return true }
        // How often it crosses its middle in the last 40 thousandths of a second.
        let middle = (high + low) * 0.5;
        x.windows(2).filter(|w| (w[0] < middle) != (w[1] < middle)).count() < 3
    }
    pub fn range(&self) -> (f32, f32) {
        let r = self.far.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |m, v| (m.0.min(v.0), m.1.max(v.1)));
        if r.0 <= r.1 { r } else { (0.0, 0.0) }
    }
}
