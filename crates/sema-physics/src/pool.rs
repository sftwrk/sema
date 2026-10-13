//! A persistent worker pool for fine-grained lock-step sweeps (the network
//! engine runs two to four sweeps per 0.25 ms step, thousands per second).
//!
//! A general work-stealing pool pays a thread wake-up on every sweep, which
//! at ~10–60 µs per sweep erased most of the parallel gain for 1200 cells. Here
//! each worker owns a fixed partition index, spins briefly on an epoch counter
//! between sweeps (so back-to-back sweeps start within ~1 µs), and parks after
//! [`SPIN`] of idleness so a paused engine costs no CPU. The caller thread
//! runs partition 0 itself and waits for the others: a sweep is a barrier.
//!
//! Partitions are fixed, contiguous, and write disjoint data, so results do
//! not depend on the worker count or on scheduling.

use std::any::Any;
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::{self, Thread};
use std::time::{Duration, Instant};

/// How long an idle worker spins before parking.
const SPIN: Duration = Duration::from_micros(200);

type Job = *const (dyn Fn(usize) + Sync);
type Panic = Box<dyn Any + Send + 'static>;

struct Shared {
    epoch: AtomicUsize,
    remaining: AtomicUsize,
    job: Mutex<Option<SendJob>>,
    /// The first panic payload of a worker partition in the current sweep;
    /// `run` re-raises it on the caller after the barrier.
    panic: Mutex<Option<Panic>>,
    parked: Vec<AtomicBool>,
    threads: Mutex<Vec<Thread>>,
    caller: Mutex<Option<Thread>>,
}

#[derive(Clone, Copy)]
struct SendJob(Job);
// SAFETY: the pointee is `Sync` and outlives every use (`run` waits for all
// partitions before returning).
unsafe impl Send for SendJob {}

pub struct Pool {
    shared: Arc<Shared>,
    workers: usize,
    busy: Mutex<()>,
}

/// Process-wide pool sized by `SEMA_PHYSICS_THREADS` (default: available
/// parallelism capped at 8, since efficiency cores would set the pace of a
/// lock-step sweep).
pub static POOL: LazyLock<Pool> = LazyLock::new(|| {
    let available = thread::available_parallelism().map_or(1, |n| n.get());
    let threads = std::env::var("SEMA_PHYSICS_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .filter(|n| *n >= 1)
        .unwrap_or_else(|| available.min(8));
    Pool::new(threads)
});

impl Pool {
    pub fn new(threads: usize) -> Pool {
        let threads = threads.max(1);
        let shared = Arc::new(Shared {
            epoch: AtomicUsize::new(0),
            remaining: AtomicUsize::new(0),
            job: Mutex::new(None),
            panic: Mutex::new(None),
            parked: (0..threads).map(|_| AtomicBool::new(false)).collect(),
            threads: Mutex::new(Vec::new()),
            caller: Mutex::new(None),
        });
        let mut handles = Vec::new();
        for k in 1..threads {
            let s = Arc::clone(&shared);
            let h = thread::Builder::new()
                .name(format!("sema-physics-worker-{k}"))
                .spawn(move || worker(s, k))
                .expect("spawn physics worker");
            handles.push(h.thread().clone());
        }
        *shared.threads.lock().unwrap_or_else(|p| p.into_inner()) = handles;
        Pool {
            shared,
            workers: threads,
            busy: Mutex::new(()),
        }
    }

    /// Number of partitions a sweep is split into.
    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Run `f(k)` for every partition `k in 0..workers()`, in parallel, and
    /// return when all have finished.
    ///
    /// Panic-safe: a panicking partition (on a worker or on the caller) is
    /// caught, the barrier still completes (every worker has left `f` before
    /// `run` returns or unwinds, so the lifetime-erased pointer never
    /// outlives the borrow), and the first payload — the caller's own, else a
    /// worker's — is re-raised on the caller. Workers survive, so later sweeps
    /// keep working.
    pub fn run(&self, f: &(dyn Fn(usize) + Sync)) {
        if self.workers == 1 {
            f(0);
            return;
        }
        // One sweep at a time per pool (engines on several threads share it).
        let _guard = self.busy.lock().unwrap_or_else(|p| p.into_inner());
        let s = &self.shared;
        // SAFETY: erase the borrow's lifetime; we wait below (also when `f(0)`
        // panics, which is caught) until every worker has finished with the
        // pointer, then clear it.
        let job: Job = unsafe {
            std::mem::transmute::<&(dyn Fn(usize) + Sync), &'static (dyn Fn(usize) + Sync)>(f)
        };
        *s.panic.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *s.job.lock().unwrap_or_else(|p| p.into_inner()) = Some(SendJob(job));
        *s.caller.lock().unwrap_or_else(|p| p.into_inner()) = Some(thread::current());
        s.remaining.store(self.workers - 1, Ordering::Release);
        s.epoch.fetch_add(1, Ordering::AcqRel);
        for (k, t) in s
            .threads
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .enumerate()
        {
            if s.parked[k + 1].load(Ordering::Acquire) {
                t.unpark();
            }
        }
        let own = catch_unwind(AssertUnwindSafe(|| f(0))).err();
        let start = Instant::now();
        while s.remaining.load(Ordering::Acquire) != 0 {
            if start.elapsed() < SPIN {
                std::hint::spin_loop();
            } else {
                thread::park_timeout(Duration::from_micros(50));
            }
        }
        *s.job.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let worker = s.panic.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(payload) = own.or(worker) {
            resume_unwind(payload);
        }
    }
}

fn worker(s: Arc<Shared>, k: usize) {
    let mut seen = 0usize;
    loop {
        let mut idle = Instant::now();
        loop {
            let e = s.epoch.load(Ordering::Acquire);
            if e != seen {
                seen = e;
                break;
            }
            if idle.elapsed() < SPIN {
                std::hint::spin_loop();
            } else {
                s.parked[k].store(true, Ordering::Release);
                // Re-check after announcing the park to avoid a lost wake-up.
                if s.epoch.load(Ordering::Acquire) == seen {
                    thread::park_timeout(Duration::from_millis(50));
                }
                s.parked[k].store(false, Ordering::Release);
                idle = Instant::now();
            }
        }
        let job = *s.job.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(SendJob(job)) = job {
            // SAFETY: `run` keeps the closure alive until `remaining` hits 0.
            let f = unsafe { &*job };
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| f(k))) {
                let mut slot = s.panic.lock().unwrap_or_else(|p| p.into_inner());
                if slot.is_none() {
                    *slot = Some(payload);
                }
            }
        }
        if s.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
            if let Some(t) = s.caller.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
                t.unpark();
            }
        }
    }
}
