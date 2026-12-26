//! Heavy work, such as exports, shares as many processor cores as the user allows.

use std::marker::PhantomData;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};

use crate::lock;
use crate::settings::Shelf;

pub struct Cores {
    settings: Arc<Shelf>,
    used: Mutex<usize>,
    freed: Condvar,
    /// How many wait for one.
    waiting: AtomicUsize,
}

/// A core in use. Meanwhile its thread gives way to the music and to other programs.
pub struct Core<'a> {
    of: &'a Cores,
    // The priority belongs to the thread, so this must end where it began.
    _here: PhantomData<*const ()>,
}

/// How many cores this computer has.
pub fn all() -> usize {
    std::thread::available_parallelism().map_or(1, |n| n.get())
}

/// GB of memory in this computer.
pub fn memory() -> f64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::SystemInformation::*;
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 { return m.ullTotalPhys as f64 / 1e9 }
    }
    8.0
}

/// GB of memory that Kanade uses now, with the plugins it runs.
pub fn memory_used() -> f64 {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::ProcessStatus::*;
        use windows_sys::Win32::System::Threading::*;
        let of = |h| {
            let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
            if K32GetProcessMemoryInfo(h, &mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32) != 0 { m.PagefileUsage as f64 } else { 0.0 }
        };
        let plugins: f64 = kanade_plugins::processes().into_iter().map(|p| {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, p);
            if h.is_null() { return 0.0 }
            let x = of(h);
            CloseHandle(h);
            x
        }).sum();
        (of(GetCurrentProcess()) + plugins) / 1e9
    }
    #[cfg(not(windows))]
    0.0
}

impl Cores {
    pub(crate) fn new(settings: Arc<Shelf>) -> Self {
        Self { settings, used: Mutex::new(0), freed: Condvar::new(), waiting: AtomicUsize::new(0) }
    }
    pub fn limit(&self) -> usize {
        self.settings.get().cores()
    }
    fn is_full(&self) -> bool {
        memory_used() > self.settings.get().memory_gb() as f64
    }
    /// Waits for a free core, and for memory.
    pub fn take(&self) -> Core<'_> {
        self.waiting.fetch_add(1, Relaxed);
        let mut used = lock(&self.used);
        // The first may always work, or nothing would ever end.
        while *used >= self.limit() || *used > 0 && self.is_full() {
            // The limit may be raised meanwhile, which nothing announces.
            used = self.freed.wait_timeout(used, std::time::Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
        }
        *used += 1;
        drop(used);
        self.waiting.fetch_sub(1, Relaxed);
        Core::new(self)
    }
    /// Further cores for a song that is being played into memory, as long as nobody else needs them.
    pub(crate) fn lend(&self) -> Lent<'_> {
        Lent { of: self, many: 0 }
    }
    fn spare(&self) -> Option<Core<'_>> {
        let mut used = lock(&self.used);
        if *used >= self.limit() || *used > 0 && self.is_full() { return None }
        *used += 1;
        drop(used);
        Some(Core::new(self))
    }
    /// Works through a list, on several cores when they are free. The results keep their order.
    pub fn share<T: Sync, R: Send>(&self, list: &[T], work: impl Fn(&T) -> R + Sync) -> Vec<R> {
        let (next, done) = (AtomicUsize::new(0), Mutex::new(list.iter().map(|_| None).collect::<Vec<Option<R>>>()));
        let run = || while let Some((i, x)) = { let i = next.fetch_add(1, Relaxed); list.get(i).map(|x| (i, x)) } {
            let r = work(x);
            lock(&done)[i] = Some(r);
        };
        let _mine = self.take();
        let job = crate::jobs::here();
        std::thread::scope(|s| {
            for _ in 1..self.limit().min(list.len()) {
                let job = job.clone();
                let run = &run;
                s.spawn(move || if let Some(_core) = self.spare() { let _on = crate::jobs::work_for(job); run() });
            }
            run();
        });
        done.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().flatten().collect()
    }
}

/// Cores that nobody needs right now.
pub(crate) struct Lent<'a> {
    of: &'a Cores,
    many: usize,
}

impl Lent<'_> {
    /// How many there are now. To be asked often: when others wait, all go back.
    pub fn now(&mut self) -> usize {
        let limit = self.of.limit();
        let mut used = lock(&self.of.used);
        let others = *used - self.many;
        let many = if self.of.waiting.load(Relaxed) > 0 { 0 } else { limit.saturating_sub(others) };
        *used = others + many;
        drop(used);
        if many < self.many { self.of.freed.notify_all() }
        self.many = many;
        many
    }
}

impl Drop for Lent<'_> {
    fn drop(&mut self) {
        *lock(&self.of.used) -= self.many;
        self.of.freed.notify_all();
    }
}

impl<'a> Core<'a> {
    fn new(of: &'a Cores) -> Self {
        calm(true);
        Self { of, _here: PhantomData }
    }
}

impl Drop for Core<'_> {
    fn drop(&mut self) {
        calm(false);
        *lock(&self.of.used) -= 1;
        self.of.freed.notify_one();
    }
}

fn calm(on: bool) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::*;
        SetThreadPriority(GetCurrentThread(), if on { THREAD_PRIORITY_BELOW_NORMAL } else { THREAD_PRIORITY_NORMAL });
    }
    #[cfg(not(windows))]
    let _ = on;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_more_than_allowed() {
        let shelf = Arc::new(Shelf::open(std::env::temp_dir().join("kanade-cores-none.json")));
        let cores = Cores::new(shelf);
        let limit = cores.limit();
        let (now, most) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let work = |x: &usize| {
            most.fetch_max(now.fetch_add(1, Relaxed) + 1, Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(5));
            now.fetch_sub(1, Relaxed);
            x * 2
        };
        let list: Vec<usize> = (0..40).collect();
        // Two agents at once share the same cores.
        std::thread::scope(|s| for _ in 0..2 { s.spawn(|| assert_eq!(cores.share(&list, work), list.iter().map(|x| x * 2).collect::<Vec<_>>())); });
        assert!(most.load(Relaxed) <= limit, "{} of {limit}", most.load(Relaxed));
        assert_eq!(*lock(&cores.used), 0);
    }

    #[test]
    fn lent_cores_go_back_when_others_wait() {
        let cores = Cores::new(Arc::new(Shelf::open(std::env::temp_dir().join("kanade-cores-none.json"))));
        let limit = cores.limit();
        let _mine = cores.take();
        let mut lent = cores.lend();
        assert_eq!(lent.now(), limit - 1);
        if limit > 1 {
            std::thread::scope(|s| {
                let other = s.spawn(|| drop(cores.take()));
                while !other.is_finished() { assert!(lent.now() < limit); std::thread::yield_now() }
            });
        }
        drop(lent);
        assert_eq!(*lock(&cores.used), 1);
    }
}
