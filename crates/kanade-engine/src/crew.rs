//! Shares the tracks of a block of sound between several cores.
//!
//! The thread that asks for sound works too, and takes whatever nobody else has begun, so it never waits for a helper
//! that sleeps. Helpers allocate nothing and lock nothing. A job begins once all that it hears have ended, and what it
//! gives does not depend on who does it, so a song sounds the same on one core and on many.

use std::cell::UnsafeCell;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering::*, fence};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

/// Jobs in an order in which each only waits for earlier ones.
pub(crate) trait Jobs: Sync {
    fn count(&self) -> usize;
    /// How many others job `i` waits for. One that is named twice counts twice.
    fn waits(&self, i: usize) -> usize;
    /// Those that wait for job `i`.
    fn then(&self, i: usize) -> &[usize];
    /// # Safety
    /// Only once for each job, and after all that it waits for.
    unsafe fn run(&self, i: usize);
}

/// Looks for work before a helper goes to sleep. Waking it takes longer than most jobs.
const PATIENCE: Duration = Duration::from_micros(60);

struct Board {
    /// Which round this is (upper half), and how many of its jobs somebody has taken.
    taken: AtomicU64,
    /// Which round this is, and how many of its jobs could be taken so far.
    ready: AtomicU64,
    /// The jobs that could be taken, in that order, each with its round.
    list: Box<[AtomicU64]>,
    /// How many others each job still waits for.
    left: Box<[AtomicU32]>,
    done: AtomicUsize,
    /// Only to be read by who has taken a job, as the round lasts until that job is done.
    jobs: UnsafeCell<Option<&'static dyn Jobs>>,
    /// So many helpers may work now.
    allowed: AtomicUsize,
    asleep: Box<[AtomicBool]>,
    /// There is enough to do for others to be woken.
    much: AtomicBool,
    /// Time all jobs of this round took together, in nanoseconds.
    spent: AtomicU64,
    broken: AtomicBool,
    end: AtomicBool,
}

// SAFETY: `jobs` is written only between two rounds, when nobody can hold a job.
unsafe impl Sync for Board {}
unsafe impl Send for Board {}

const LOW: u64 = u32::MAX as u64;

impl Board {
    fn can_take(&self) -> bool {
        let (t, r) = (self.taken.load(Acquire), self.ready.load(Acquire));
        t >> 32 == r >> 32 && t & LOW < r & LOW
    }
    fn take(&self) -> Option<usize> {
        loop {
            let (t, r) = (self.taken.load(Acquire), self.ready.load(Acquire));
            if t >> 32 != r >> 32 || t & LOW >= r & LOW { return None }
            // Fails when another was faster, or a new round has begun.
            if self.taken.compare_exchange_weak(t, t + 1, AcqRel, Relaxed).is_err() { continue }
            loop {
                // Its place is counted a moment before it is filled.
                let x = self.list[(t & LOW) as usize].load(Acquire);
                if x >> 32 == t >> 32 { return Some((x & LOW) as usize) }
                std::hint::spin_loop();
            }
        }
    }
    fn offer(&self, job: usize) {
        let r = self.ready.fetch_add(1, AcqRel);
        self.list[(r & LOW) as usize].store(r >> 32 << 32 | job as u64, Release);
    }
    /// Does a job that was taken. Afterwards the round may be over, so nothing of it may be touched.
    fn work(&self, job: usize, helpers: &[Thread]) {
        let from = Instant::now();
        // SAFETY: the job was taken, so its round lasts, and what it waits for is done.
        let jobs = unsafe { (*self.jobs.get()).expect("a round has jobs") };
        if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { jobs.run(job) })).is_err() { self.broken.store(true, Release) }
        let mut free = 0;
        for &next in jobs.then(job) {
            if self.left[next].fetch_sub(1, AcqRel) == 1 {
                self.offer(next);
                free += 1;
            }
        }
        // One of them is for whoever just finished.
        if free > 1 && self.much.load(Relaxed) { self.wake(free - 1, helpers) }
        self.spent.fetch_add(from.elapsed().as_nanos() as u64, Relaxed);
        self.done.fetch_add(1, Release);
    }
    fn wake(&self, mut many: usize, helpers: &[Thread]) {
        fence(SeqCst);
        for (sleeps, h) in self.asleep.iter().zip(helpers).take(self.allowed.load(Relaxed)) {
            if many == 0 { break }
            if sleeps.load(Relaxed) && sleeps.swap(false, AcqRel) {
                h.unpark();
                many -= 1;
            }
        }
    }
}

pub(crate) struct Crew {
    board: Arc<Board>,
    helpers: Vec<Thread>,
    ends: Vec<JoinHandle<()>>,
    round: u32,
    live: bool,
    /// Seconds a round takes when one does it all, lately.
    needs: f32,
}

impl Crew {
    /// `live` helpers are as urgent as the sound itself. The others give way to everything else.
    pub fn new(helpers: usize, most: usize, live: bool) -> Self {
        let board = Arc::new(Board {
            taken: AtomicU64::new(0), ready: AtomicU64::new(0), list: (0..most).map(|_| AtomicU64::new(0)).collect(), left: (0..most).map(|_| AtomicU32::new(0)).collect(),
            done: AtomicUsize::new(0), jobs: UnsafeCell::new(None), allowed: AtomicUsize::new(0), asleep: (0..helpers).map(|_| AtomicBool::new(false)).collect(), much: AtomicBool::new(false), spent: AtomicU64::new(0), broken: AtomicBool::new(false), end: AtomicBool::new(false),
        });
        let all: Arc<std::sync::OnceLock<Vec<Thread>>> = Arc::default();
        let ends: Vec<_> = (0..helpers).filter_map(|i| {
            let (board, all) = (board.clone(), all.clone());
            std::thread::Builder::new().name(format!("sound {}", i + 1)).spawn(move || help(i, &board, all.wait(), live)).ok()
        }).collect();
        let helpers: Vec<Thread> = ends.iter().map(|e| e.thread().clone()).collect();
        let _ = all.set(helpers.clone());
        Self { board, helpers, ends, round: 0, live, needs: 0.0 }
    }
    pub fn helpers(&self) -> usize {
        self.helpers.len()
    }

    /// Does all jobs, with at most so many helpers. `time` is how long a round may take, in seconds: with little to do,
    /// waking others would only cost, so they sleep on until a round lasts longer than that.
    pub fn run(&mut self, jobs: &dyn Jobs, most: usize, time: f32) {
        let n = jobs.count();
        let helpers = most.min(self.helpers.len()).min(n.saturating_sub(1));
        let little = if self.live { time * 0.06 } else { 0.0 };
        let from = Instant::now();
        if helpers == 0 || n > self.board.list.len() {
            // SAFETY: one after the other, in an order in which each only waits for earlier ones.
            for i in 0..n { unsafe { jobs.run(i) } }
            return;
        }
        let b = &*self.board;
        self.round = self.round.wrapping_add(1);
        let round = (self.round as u64) << 32;
        // SAFETY: the last round is over, and nobody reads this without a job of the new one. This does not return before all are done.
        unsafe { *b.jobs.get() = Some(std::mem::transmute::<&dyn Jobs, &'static dyn Jobs>(jobs)) }
        b.allowed.store(helpers, Relaxed);
        b.done.store(0, Relaxed);
        b.spent.store(0, Relaxed);
        for i in 0..n { b.left[i].store(jobs.waits(i) as u32, Relaxed) }
        let mut first = 0;
        for i in (0..n).filter(|i| jobs.waits(*i) == 0) {
            b.list[first].store(round | i as u64, Relaxed);
            first += 1;
        }
        b.ready.store(round | first as u64, Release);
        b.taken.store(round, Release);
        let mut much = self.needs >= little;
        b.much.store(much, Relaxed);
        if much { b.wake(first.saturating_sub(1), &self.helpers) }
        let mut idle: Option<Instant> = None;
        while b.done.load(Acquire) < n {
            if let Some(job) = b.take() {
                b.work(job, &self.helpers);
                idle = None;
                if !much && from.elapsed().as_secs_f32() > little {
                    much = true;
                    b.much.store(true, Relaxed);
                    b.wake(helpers, &self.helpers);
                }
                continue;
            }
            // The rest is being done. Only a plugin makes this last.
            match idle.get_or_insert_with(Instant::now).elapsed() {
                t if t < Duration::from_micros(300) => std::hint::spin_loop(),
                _ => std::thread::sleep(Duration::from_micros(50)),
            }
        }
        unsafe { *b.jobs.get() = None }
        let spent = b.spent.load(Relaxed) as f32 * 1e-9;
        let broken = b.broken.swap(false, AcqRel);
        self.note(spent);
        if broken { panic!("a track could not be played") }
    }
    /// More work is believed at once, less only slowly.
    fn note(&mut self, seconds: f32) {
        self.needs = if seconds > self.needs { seconds } else { self.needs + (seconds - self.needs) * 0.02 };
    }
}

impl Drop for Crew {
    fn drop(&mut self) {
        self.board.end.store(true, SeqCst);
        for h in &self.helpers { h.unpark() }
        for e in self.ends.drain(..) { let _ = e.join(); }
    }
}

fn help(i: usize, b: &Board, all: &[Thread], live: bool) {
    crate::fast_floats();
    priority(live);
    let mut idle: Option<Instant> = None;
    while !b.end.load(Acquire) {
        if i < b.allowed.load(Relaxed) && let Some(job) = b.take() {
            b.work(job, all);
            idle = None;
            continue;
        }
        if idle.get_or_insert_with(Instant::now).elapsed() < PATIENCE {
            std::hint::spin_loop();
            continue;
        }
        b.asleep[i].store(true, Relaxed);
        // Either this sees the work, or whoever brings it sees that this sleeps.
        fence(SeqCst);
        if !(b.end.load(Acquire) || i < b.allowed.load(Relaxed) && b.can_take()) { std::thread::park() }
        b.asleep[i].store(false, Relaxed);
        idle = None;
    }
}

/// Asks for this thread to run on the fast cores of a processor that also has slow ones, which take about twice as long.
/// Windows would choose anew each time.
pub(crate) fn prefer_fast() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::*;
        use windows_sys::Win32::System::Threading::*;
        static FAST: std::sync::OnceLock<Vec<u32>> = std::sync::OnceLock::new();
        let fast = FAST.get_or_init(|| {
            let mut long = 0;
            GetSystemCpuSetInformation(std::ptr::null_mut(), 0, &mut long, std::ptr::null_mut(), 0);
            // In eights, as the entries want to lie on such borders.
            let mut data = vec![0u64; long as usize / 8 + 1];
            if GetSystemCpuSetInformation(data.as_mut_ptr().cast(), long, &mut long, std::ptr::null_mut(), 0) == 0 { return vec![] }
            let (mut at, mut all) = (0usize, vec![]);
            while at + size_of::<SYSTEM_CPU_SET_INFORMATION>() <= long as usize {
                let x = &*data.as_ptr().byte_add(at).cast::<SYSTEM_CPU_SET_INFORMATION>();
                if x.Size == 0 { break }
                if x.Type == CpuSetInformation { all.push((x.Anonymous.CpuSet.EfficiencyClass, x.Anonymous.CpuSet.Id)) }
                at += x.Size as usize;
            }
            let best = all.iter().map(|x| x.0).max().unwrap_or(0);
            // Nothing to ask for where all are alike.
            if all.iter().all(|x| x.0 == best) { vec![] } else { all.into_iter().filter(|x| x.0 == best).map(|x| x.1).collect() }
        });
        if !fast.is_empty() { SetThreadSelectedCpuSets(GetCurrentThread(), fast.as_ptr(), fast.len() as u32); }
    }
}

/// Makes this thread as urgent as sound is, or lets everything else go before it.
pub(crate) fn priority(live: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::*;
        if !live {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            return;
        }
        // What Windows offers to programs that must be on time. It ends with the thread.
        prefer_fast();
        let (name, mut index): (Vec<u16>, u32) = ("Pro Audio\0".encode_utf16().collect(), 0);
        if AvSetMmThreadCharacteristicsW(name.as_ptr(), &mut index).is_null() { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL); }
    }
    #[cfg(not(windows))]
    let _ = live;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each job notes when it ran; none may come before what it waits for.
    struct Web { before: Vec<Vec<usize>>, then: Vec<Vec<usize>>, order: Vec<AtomicUsize>, clock: AtomicUsize }
    impl Jobs for Web {
        fn count(&self) -> usize { self.before.len() }
        fn waits(&self, i: usize) -> usize { self.before[i].len() }
        fn then(&self, i: usize) -> &[usize] { &self.then[i] }
        unsafe fn run(&self, i: usize) {
            assert_eq!(self.order[i].load(Acquire), 0, "job {i} ran twice");
            for &b in &self.before[i] { assert!(self.order[b].load(Acquire) > 0, "job {i} ran before {b}") }
            for _ in 0..(i * 37 % 200) { std::hint::spin_loop() }
            self.order[i].store(self.clock.fetch_add(1, AcqRel) + 1, Release);
        }
    }

    #[test]
    fn everything_is_done_once_and_in_order() {
        let mut crew = Crew::new(3, 64, false);
        let mut seed = 1u32;
        let mut dice = move |n: usize| { seed = seed.wrapping_mul(1664525).wrapping_add(1013904223); (seed >> 16) as usize % n };
        for round in 0..4000 {
            let n = 1 + dice(40);
            let before: Vec<Vec<usize>> = (0..n).map(|i| if i == 0 { vec![] } else { (0..dice(4)).map(|_| dice(i)).collect() }).collect();
            let mut then = vec![vec![]; n];
            for (i, b) in before.iter().enumerate() { for &b in b { then[b].push(i) } }
            let web = Web { before, then, order: (0..n).map(|_| AtomicUsize::new(0)).collect(), clock: AtomicUsize::new(0) };
            crew.run(&web, round % 4, 1.0);
            assert!(web.order.iter().all(|o| o.load(Relaxed) > 0));
            // Now and then they fall asleep in between.
            if round % 400 == 0 { std::thread::sleep(Duration::from_millis(1)) }
        }
    }

    #[test]
    fn a_failure_reaches_whoever_asked() {
        struct Bad;
        impl Jobs for Bad {
            fn count(&self) -> usize { 8 }
            fn waits(&self, _: usize) -> usize { 0 }
            fn then(&self, _: usize) -> &[usize] { &[] }
            unsafe fn run(&self, i: usize) { if i == 5 { panic!("on purpose") } }
        }
        let mut crew = Crew::new(2, 8, false);
        assert!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crew.run(&Bad, 2, 1.0))).is_err());
    }
}
