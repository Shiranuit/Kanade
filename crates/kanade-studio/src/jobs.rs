//! Work that takes a while: who asked for it, how far it is, and what came of it. Any of it can be stopped.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use kanade_core::{Author, Error, Result, SongId, fail};

use crate::lock;

/// What came of it: words, and pictures as PNG.
#[derive(Debug, Clone, Default)]
pub struct Reply {
    pub text: String,
    pub pictures: Vec<Vec<u8>>,
}

impl<T: Into<String>> From<T> for Reply {
    fn from(text: T) -> Self {
        Self { text: text.into(), pictures: vec![] }
    }
}

pub struct Job {
    pub id: u64,
    pub what: String,
    pub by: Author,
    pub song: Option<SongId>,
    pub began: Instant,
    progress: AtomicU32,
    stopped: AtomicBool,
    end: Mutex<Option<(Result<Reply>, Duration)>>,
    ended: Condvar,
}

thread_local! {
    static HERE: RefCell<Option<Arc<Job>>> = const { RefCell::new(None) };
}

/// The job this thread works for.
pub fn here() -> Option<Arc<Job>> {
    HERE.with_borrow(|h| h.clone())
}
/// Says how far the job is, from 0 to 1. False when it is to stop.
pub fn tell(progress: f32) -> bool {
    here().is_none_or(|j| {
        j.progress.store((progress.clamp(0.0, 1.0) * 1000.0) as u32, Relaxed);
        !j.is_stopped()
    })
}
/// False when the job of this thread is to stop.
pub fn go_on() -> bool {
    here().is_none_or(|j| !j.is_stopped())
}

/// While this lives, the thread works for a job.
pub struct Working(Option<Arc<Job>>);

pub fn work_for(job: Option<Arc<Job>>) -> Working {
    Working(HERE.replace(job))
}

impl Drop for Working {
    fn drop(&mut self) {
        HERE.set(self.0.take());
    }
}

impl Job {
    /// From 0 to 1.
    pub fn progress(&self) -> f32 {
        self.progress.load(Relaxed) as f32 / 1000.0
    }
    pub fn stop(&self) {
        self.stopped.store(true, Relaxed);
    }
    pub fn is_stopped(&self) -> bool {
        self.stopped.load(Relaxed)
    }
    pub fn is_running(&self) -> bool {
        lock(&self.end).is_none()
    }
    /// What came of it, once it is over.
    pub fn result(&self) -> Option<Result<Reply>> {
        lock(&self.end).as_ref().map(|e| e.0.clone())
    }
    /// How long it has taken, or took.
    pub fn time(&self) -> Duration {
        lock(&self.end).as_ref().map_or_else(|| self.began.elapsed(), |e| e.1)
    }
    pub fn wait(&self, most: Duration) -> Option<Result<Reply>> {
        let g = lock(&self.end);
        self.ended.wait_timeout_while(g, most, |e| e.is_none()).unwrap_or_else(|e| e.into_inner()).0.as_ref().map(|e| e.0.clone())
    }
    /// Does the work on this thread.
    pub fn run(self: &Arc<Self>, work: impl FnOnce() -> Result<Reply>) -> Result<Reply> {
        let _on = work_for(Some(self.clone()));
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| fail("Kanade failed while doing this. The song was not changed"));
        let done = if self.is_stopped() && done.is_err() { Err(Error("Stopped".into())) } else { done };
        *lock(&self.end) = Some((done.clone(), self.began.elapsed()));
        self.ended.notify_all();
        done
    }
}

/// All work, the newest last.
#[derive(Default)]
pub struct Jobs {
    list: Mutex<(u64, Vec<Arc<Job>>)>,
}

impl Jobs {
    pub fn begin(&self, what: impl Into<String>, by: Author, song: Option<SongId>) -> Arc<Job> {
        let (next, list) = &mut *lock(&self.list);
        *next += 1;
        // Results of old work are forgotten, and of short work at once.
        let over = list.iter().filter(|j| !j.is_running()).count();
        let mut spare = over.saturating_sub(40);
        list.retain(|j| j.is_running() || { let keep = spare == 0; spare = spare.saturating_sub(1); keep });
        list.retain(|j| j.is_running() || j.time() > Duration::from_millis(400));
        let job = Arc::new(Job { id: *next, what: what.into(), by, song, began: Instant::now(), progress: AtomicU32::new(0), stopped: AtomicBool::new(false), end: Mutex::default(), ended: Condvar::new() });
        list.push(job.clone());
        job
    }
    /// What runs, and lately ran, except for what is over in no time.
    pub fn list(&self) -> Vec<Arc<Job>> {
        lock(&self.list).1.iter().filter(|j| j.time() > Duration::from_millis(400)).cloned().collect()
    }
    pub fn running(&self) -> Vec<Arc<Job>> {
        self.list().into_iter().filter(|j| j.is_running()).collect()
    }
    pub fn get(&self, id: u64) -> Result<Arc<Job>> {
        lock(&self.list).1.iter().find(|j| j.id == id).cloned().ok_or_else(|| Error(format!("There is no job {id}. It may be long over")))
    }
}
