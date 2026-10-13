//! Common engine machinery (docs/PHYSICS.md "Engines"): synchronous
//! stepping, a background driver that advances simulated time at a
//! sim-per-wall rate, a double-buffered published state that `snapshot`
//! reads without waiting on the stepping thread, and a queue of commands
//! applied between steps with their simulated timestamp journaled.
//!
//! Determinism: an engine's trajectory is a function of its initial state
//! and of the (step index, command) sequence. The driver only ever advances
//! whole steps; a command is applied at a step boundary and the journal
//! records that boundary, so any run replays bit-identically by applying the
//! same commands at the same steps. Commands given an explicit `at` time are
//! applied at the first boundary whose time is `>= at`, independent of wall
//! timing.
//!
//! A runner may also be driven by a [`crate::group::Group`] (several engines
//! on one simulated clock); while it is, its own `step`/`run`/`pause`/`stop`
//! are errors and its commands queue for the group's next boundary.

use std::any::Any;
use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::frame::{event_kind, EngineKind, Event};
use crate::PhysicsError;

/// A native engine the [`Runner`] drives.
pub trait Engine: Send + 'static {
    /// State copied out for snapshots (the published half of the double buffer).
    type Published: Default + Send + Sync + 'static;
    const KIND: EngineKind;
    /// Step size, seconds.
    fn dt(&self) -> f64;
    /// Simulated time, seconds.
    fn time(&self) -> f64;
    fn steps(&self) -> u64;
    /// Advance `n` whole steps.
    fn step(&mut self, n: u64);
    /// Fallible numerical stepping. Engines with bounded adaptive work
    /// override this so numerical failure reaches the runtime without a panic.
    fn checked_step(&mut self, n: u64) -> Result<(), PhysicsError> {
        self.step(n);
        Ok(())
    }
    /// Copy the state a snapshot needs into `into` (reusing its allocations).
    fn publish(&self, into: &mut Self::Published);
    /// Engine-specific observables (`observe()` adds the common ones).
    fn observe(&self) -> Vec<(String, f64)>;
    /// Move the engine's own events (reactions, transitions, …) recorded since
    /// the previous call into `into`. Engines without events keep the default.
    fn take_events(&mut self, _into: &mut Vec<Event>) {}
}

/// The mutation a queued [`Command`] performs. Fallible: a command whose
/// precondition no longer holds when it lands (validated at the call, but
/// the engine moved on) is journaled with its error instead of panicking.
pub type Apply<E> = Box<dyn FnOnce(&mut E) -> Result<(), PhysicsError> + Send>;

/// A queued mutation, applied between steps.
pub struct Command<E> {
    /// Apply at the first step boundary with time `>= at` (seconds); `None`
    /// applies at the next boundary.
    pub at: Option<f64>,
    pub label: String,
    pub apply: Apply<E>,
}

/// One applied command.
#[derive(Clone, Debug, PartialEq)]
pub struct JournalEntry {
    pub seq: u64,
    pub label: String,
    pub requested_at: Option<f64>,
    /// Simulated time (s) and step index of the boundary it was applied at.
    pub time: f64,
    pub step: u64,
    /// `Some(message)` when the command failed at its boundary (it changed
    /// nothing; `observe()["failed_commands"]` counts these).
    pub error: Option<String>,
}

/// The published half of the double buffer.
pub struct Published<P> {
    pub time: f64,
    pub step: u64,
    pub data: P,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Mode {
    Idle,
    Running {
        rate: f64,
    },
    Paused,
    /// Driven by a [`crate::group::Group`].
    Grouped,
    Stopping,
}

#[derive(Default, Clone, Copy)]
pub(crate) struct Stats {
    /// Exponential average of wall nanoseconds per step.
    pub(crate) ns_per_step: f64,
    /// Sim seconds advanced / wall seconds while running (last window).
    pub(crate) achieved_rate: f64,
    /// Times the driver fell more than 250 ms of wall time behind and
    /// re-anchored its clock instead of trying to catch up.
    pub(crate) lag_resets: u64,
}

impl Stats {
    pub(crate) fn record(&mut self, steps: u64, wall: Duration, achieved: Option<f64>) {
        if steps > 0 {
            let ns = wall.as_nanos() as f64 / steps as f64;
            self.ns_per_step = if self.ns_per_step == 0.0 {
                ns
            } else {
                0.8 * self.ns_per_step + 0.2 * ns
            };
        }
        if let Some(rate) = achieved {
            self.achieved_rate = rate;
        }
    }
}

struct Shared<E: Engine> {
    engine: Mutex<E>,
    queue: Mutex<VecDeque<(u64, Command<E>)>>,
    pending: AtomicUsize,
    next_seq: Mutex<u64>,
    published: Mutex<Arc<Published<E::Published>>>,
    spare: Mutex<Option<Published<E::Published>>>,
    events: Mutex<Vec<Event>>,
    journal: Mutex<Vec<JournalEntry>>,
    control: Mutex<Mode>,
    wake: Condvar,
    stats: Mutex<Stats>,
    stop_flag: AtomicBool,
    dropped_events: AtomicUsize,
    failed_commands: AtomicUsize,
    /// Set when stepping panicked (an engine bug): the engine state is no
    /// longer trustworthy, so every later step/run/command is an error.
    fault: Mutex<Option<String>>,
}

pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

/// Cap on queued events kept between snapshots (oldest dropped first; the
/// drop count is reported by `observe()`).
const MAX_EVENTS: usize = 65_536;
/// Target wall time per driver chunk: bounds command latency and snapshot age.
pub(crate) const CHUNK_WALL: Duration = Duration::from_millis(4);
/// The driver re-anchors instead of catching up past this much wall lag.
pub(crate) const MAX_LAG_WALL: f64 = 0.25;
/// The driver republishes at most this often (snapshot age bound).
pub(crate) const PUBLISH_EVERY: Duration = Duration::from_millis(10);

/// The text of a panic payload.
pub(crate) fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "panic".to_string()
    }
}

/// An engine plus its background driver. `Send + Sync`; the runtime keeps one
/// per Sema handle.
pub struct Runner<E: Engine> {
    shared: Arc<Shared<E>>,
    driver: Mutex<Option<JoinHandle<()>>>,
}

impl<E: Engine> Runner<E> {
    pub fn new(engine: E) -> Runner<E> {
        let mut data = E::Published::default();
        engine.publish(&mut data);
        let published = Published {
            time: engine.time(),
            step: engine.steps(),
            data,
        };
        Runner {
            shared: Arc::new(Shared {
                engine: Mutex::new(engine),
                queue: Mutex::new(VecDeque::new()),
                pending: AtomicUsize::new(0),
                next_seq: Mutex::new(0),
                published: Mutex::new(Arc::new(published)),
                spare: Mutex::new(None),
                events: Mutex::new(Vec::new()),
                journal: Mutex::new(Vec::new()),
                control: Mutex::new(Mode::Idle),
                wake: Condvar::new(),
                stats: Mutex::new(Stats::default()),
                stop_flag: AtomicBool::new(false),
                dropped_events: AtomicUsize::new(0),
                failed_commands: AtomicUsize::new(0),
                fault: Mutex::new(None),
            }),
            driver: Mutex::new(None),
        }
    }

    pub fn kind(&self) -> EngineKind {
        E::KIND
    }

    /// Whether a driver (its own or a group's) advances the engine: commands
    /// queue for the next boundary instead of applying at once.
    pub fn running(&self) -> bool {
        matches!(
            *lock(&self.shared.control),
            Mode::Running { .. } | Mode::Grouped
        )
    }

    /// `"idle" | "running" | "paused" | "grouped" | "failed"`.
    pub fn status(&self) -> &'static str {
        if lock(&self.shared.fault).is_some() {
            return "failed";
        }
        match *lock(&self.shared.control) {
            Mode::Idle | Mode::Stopping => "idle",
            Mode::Running { .. } => "running",
            Mode::Paused => "paused",
            Mode::Grouped => "grouped",
        }
    }

    fn healthy(&self) -> Result<(), PhysicsError> {
        self.shared.healthy()
    }

    fn not_driven(&self, what: &str) -> Result<(), PhysicsError> {
        match *lock(&self.shared.control) {
            Mode::Running { .. } => Err(PhysicsError::state(format!(
                "the engine is running in the background; pause() or stop() it before {what}"
            ))),
            Mode::Grouped => Err(PhysicsError::state(format!(
                "the engine is driven by a running physics.group; pause() or stop() the group before {what}"
            ))),
            _ => Ok(()),
        }
    }

    /// Synchronously advance `n` whole steps (applying due commands between
    /// steps). An error while a driver runs it.
    pub fn step(&self, n: u64) -> Result<(), PhysicsError> {
        self.healthy()?;
        self.not_driven("step()/advance()")?;
        let start = Instant::now();
        {
            let mut engine = lock(&self.shared.engine);
            let shared = &self.shared;
            match catch_unwind(AssertUnwindSafe(|| advance_steps(shared, &mut engine, n))) {
                Ok(Ok(())) => {}
                Ok(Err(error)) => return Err(shared.fail_numerical(error)),
                Err(payload) => return Err(shared.fail(&*payload)),
            }
            publish(&self.shared, &engine);
        }
        if n > 0 {
            lock(&self.shared.stats).record(n, start.elapsed(), None);
        }
        Ok(())
    }

    /// Synchronously advance `round(duration / dt)` steps; returns the count.
    pub fn advance(&self, duration: f64) -> Result<u64, PhysicsError> {
        if !(duration.is_finite() && duration >= 0.0) {
            return Err(PhysicsError::value(format!(
                "advance duration must be finite and non-negative, got {duration} s"
            )));
        }
        let dt = lock(&self.shared.engine).dt();
        let n = (duration / dt).round() as u64;
        self.step(n)?;
        Ok(n)
    }

    /// Queue a command. While no driver runs the engine and the command has
    /// no future `at`, it is applied immediately at the current boundary;
    /// returns whether it was. A command that fails when it lands is
    /// journaled with its error (see [`JournalEntry::error`]).
    pub fn command(&self, command: Command<E>) -> Result<bool, PhysicsError> {
        self.healthy()?;
        let seq = self.next_seq();
        if !self.running() {
            let mut engine = lock(&self.shared.engine);
            let due = command.at.is_none_or(|at| due_at(&*engine, at));
            if due && self.shared.pending.load(Ordering::Acquire) == 0 {
                apply(&self.shared, &mut engine, seq, command);
                publish(&self.shared, &engine);
                return Ok(true);
            }
        }
        lock(&self.shared.queue).push_back((seq, command));
        self.shared.pending.fetch_add(1, Ordering::AcqRel);
        Ok(false)
    }

    fn next_seq(&self) -> u64 {
        let mut next = lock(&self.shared.next_seq);
        *next += 1;
        *next
    }

    /// Apply a fallible command synchronously at the current boundary and
    /// return its result: journaled (with a `COMMAND` event) only when it
    /// succeeds. An error while a driver runs or while timed commands are
    /// queued, because the command could not land at a well-defined step.
    pub fn command_now<R>(
        &self,
        label: String,
        f: impl FnOnce(&mut E) -> Result<R, PhysicsError>,
    ) -> Result<R, PhysicsError> {
        self.healthy()?;
        self.not_driven(&format!("`{label}`"))?;
        let mut engine = lock(&self.shared.engine);
        if self.shared.pending.load(Ordering::Acquire) != 0 {
            return Err(PhysicsError::state(format!("`{label}` cannot run while timed commands are queued; configure the engine before queuing `at=` commands")));
        }
        // Run `f` first; journal (and number) the command only on success.
        let result = f(&mut engine);
        if result.is_ok() {
            let seq = self.next_seq();
            let noop = Command {
                at: None,
                label,
                apply: Box::new(|_: &mut E| Ok(())),
            };
            apply(&self.shared, &mut engine, seq, noop);
        }
        drain_engine_events(&self.shared, &mut engine);
        publish(&self.shared, &engine);
        result
    }

    /// Start (or retarget) the background driver at `rate` simulated seconds
    /// per wall second.
    pub fn run(&self, rate: f64) -> Result<(), PhysicsError> {
        if !(rate.is_finite() && rate > 0.0) {
            return Err(PhysicsError::value(format!(
                "run rate must be a finite positive sim-per-wall ratio, got {rate}"
            )));
        }
        self.healthy()?;
        {
            let mut control = lock(&self.shared.control);
            if *control == Mode::Grouped {
                return Err(PhysicsError::state(
                    "the engine is driven by a running physics.group; run the group instead",
                ));
            }
            *control = Mode::Running { rate };
        }
        self.shared.wake.notify_all();
        let mut driver = lock(&self.driver);
        if driver.is_none() {
            self.shared.stop_flag.store(false, Ordering::Release);
            let shared = Arc::clone(&self.shared);
            let handle = std::thread::Builder::new()
                .name(format!("sema-physics-{}", E::KIND.name()))
                .spawn(move || drive(shared))
                .map_err(|e| {
                    PhysicsError::state(format!("cannot start the engine driver thread: {e}"))
                })?;
            *driver = Some(handle);
        }
        Ok(())
    }

    /// Suspend the driver at the next step boundary (blocks until it has).
    pub fn pause(&self) -> Result<(), PhysicsError> {
        {
            let mut control = lock(&self.shared.control);
            match *control {
                Mode::Grouped => return Err(PhysicsError::state(
                    "the engine is driven by a running physics.group; pause() the group instead",
                )),
                Mode::Running { .. } => *control = Mode::Paused,
                _ => {}
            }
        }
        self.shared.wake.notify_all();
        // Taking the engine lock waits out the chunk in flight.
        let engine = lock(&self.shared.engine);
        publish(&self.shared, &engine);
        Ok(())
    }

    /// Stop and join the driver thread. The engine stays usable.
    pub fn stop(&self) -> Result<(), PhysicsError> {
        {
            let mut control = lock(&self.shared.control);
            if *control == Mode::Grouped {
                return Err(PhysicsError::state(
                    "the engine is driven by a running physics.group; stop() the group instead",
                ));
            }
            *control = Mode::Stopping;
        }
        self.shared.stop_flag.store(true, Ordering::Release);
        self.shared.wake.notify_all();
        if let Some(handle) = lock(&self.driver).take() {
            let _ = handle.join();
        }
        *lock(&self.shared.control) = Mode::Idle;
        let engine = lock(&self.shared.engine);
        publish(&self.shared, &engine);
        Ok(())
    }

    /// The latest published state. Never waits on the stepping thread beyond
    /// an `Arc` clone under a short lock.
    pub fn latest(&self) -> Arc<Published<E::Published>> {
        Arc::clone(&lock(&self.shared.published))
    }

    /// Events recorded since the previous call.
    pub fn take_events(&self) -> Vec<Event> {
        std::mem::take(&mut *lock(&self.shared.events))
    }

    pub fn journal(&self) -> Vec<JournalEntry> {
        lock(&self.shared.journal).clone()
    }

    /// Run `f` on the engine itself (blocks for the chunk in flight when
    /// running). For configuration calls that must validate synchronously.
    pub fn with_engine<R>(&self, f: impl FnOnce(&mut E) -> R) -> R {
        let mut engine = lock(&self.shared.engine);
        let r = f(&mut engine);
        publish(&self.shared, &engine);
        r
    }

    /// Read one authoritative channel at an idle/paused step boundary without
    /// publishing/copying the entire engine. A running/grouped engine keeps
    /// its existing published-read contract. Recheck under the engine lock:
    /// a concurrent run/group transfer must not turn this into a live read.
    pub fn read_idle<R>(&self, read: impl FnOnce(&E) -> R) -> Option<R> {
        if matches!(
            *lock(&self.shared.control),
            Mode::Running { .. } | Mode::Grouped
        ) {
            return None;
        }
        let engine = lock(&self.shared.engine);
        let control = lock(&self.shared.control);
        if matches!(*control, Mode::Running { .. } | Mode::Grouped) {
            return None;
        }
        Some(read(&engine))
    }

    /// Common observables followed by the engine's own, all at one instant:
    /// `time`/`steps` come from the engine under the same lock as its
    /// observables (waits for the chunk in flight, at most ~`CHUNK_WALL`),
    /// so ledgers such as `source_amount − rate·time` stay consistent while
    /// the engine runs.
    pub fn observe(&self) -> Vec<(String, f64)> {
        let stats = *lock(&self.shared.stats);
        let engine = lock(&self.shared.engine);
        let mut out = vec![
            ("time".to_string(), engine.time()),
            ("steps".to_string(), engine.steps() as f64),
            ("wall_ms_per_step".to_string(), stats.ns_per_step * 1e-6),
            ("achieved_rate".to_string(), stats.achieved_rate),
            ("lag_resets".to_string(), stats.lag_resets as f64),
            (
                "pending_commands".to_string(),
                self.shared.pending.load(Ordering::Acquire) as f64,
            ),
            (
                "failed_commands".to_string(),
                self.shared.failed_commands.load(Ordering::Acquire) as f64,
            ),
            (
                "dropped_events".to_string(),
                self.shared.dropped_events.load(Ordering::Acquire) as f64,
            ),
        ];
        out.extend(engine.observe());
        out
    }

    /// This runner as a [`crate::group::Group`] member.
    pub fn member(&self) -> Arc<dyn Member> {
        Arc::clone(&self.shared) as Arc<dyn Member>
    }
}

impl<E: Engine> Drop for Runner<E> {
    fn drop(&mut self) {
        self.shared.stop_flag.store(true, Ordering::Release);
        *lock(&self.shared.control) = Mode::Stopping;
        self.shared.wake.notify_all();
        if let Some(handle) = lock(&self.driver).take() {
            let _ = handle.join();
        }
    }
}

/// An engine as seen by a [`crate::group::Group`]: object-safe, `Send +
/// Sync`, shared with the group's driver thread.
pub trait Member: Send + Sync {
    fn kind(&self) -> EngineKind;
    /// Step size, seconds.
    fn dt(&self) -> f64;
    /// Simulated time, seconds (waits for the step chunk in flight).
    fn time(&self) -> f64;
    fn steps(&self) -> u64;
    /// Hand the engine to a group: an error while it runs on its own, is
    /// driven by another group, or has failed. Returns whether it was paused
    /// (restored by [`Member::release`]).
    fn join(&self) -> Result<bool, PhysicsError>;
    /// Give the engine back (`paused` restores the paused status) and publish.
    fn release(&self, paused: bool);
    /// A paused group stopped: its members (handed back paused) become idle.
    fn idle_if_paused(&self);
    /// Advance `n` whole steps under the engine lock (due commands applied
    /// between steps). An error when stepping panicked.
    fn advance(&self, n: u64) -> Result<(), PhysicsError>;
    /// Publish the current state for snapshots.
    fn publish(&self);
}

impl<E: Engine> Shared<E> {
    fn healthy(&self) -> Result<(), PhysicsError> {
        match lock(&self.fault).as_ref() {
            Some(msg) => Err(PhysicsError::state(format!(
                "the engine failed while stepping and can no longer be used: {msg}"
            ))),
            None => Ok(()),
        }
    }

    /// Record a stepping panic: the engine is marked failed (its state may be
    /// half-updated) and the error is returned.
    fn fail(&self, payload: &(dyn Any + Send)) -> PhysicsError {
        let msg = panic_message(payload);
        *lock(&self.fault) = Some(msg.clone());
        *lock(&self.control) = Mode::Idle;
        PhysicsError::state(format!("the engine failed while stepping: {msg}"))
    }

    fn fail_numerical(&self, error: PhysicsError) -> PhysicsError {
        *lock(&self.fault) = Some(error.to_string());
        *lock(&self.control) = Mode::Idle;
        error
    }
}

impl<E: Engine> Member for Shared<E> {
    fn kind(&self) -> EngineKind {
        E::KIND
    }

    fn dt(&self) -> f64 {
        lock(&self.engine).dt()
    }

    fn time(&self) -> f64 {
        lock(&self.engine).time()
    }

    fn steps(&self) -> u64 {
        lock(&self.engine).steps()
    }

    fn join(&self) -> Result<bool, PhysicsError> {
        self.healthy()?;
        let mut control = lock(&self.control);
        match *control {
            Mode::Running { .. } => Err(PhysicsError::state(format!(
                "a {} member runs on its own; stop() it before running it in a group",
                E::KIND.name()
            ))),
            Mode::Grouped => Err(PhysicsError::state(format!(
                "a {} member is already driven by another group",
                E::KIND.name()
            ))),
            Mode::Paused => {
                *control = Mode::Grouped;
                Ok(true)
            }
            Mode::Idle | Mode::Stopping => {
                *control = Mode::Grouped;
                Ok(false)
            }
        }
    }

    fn idle_if_paused(&self) {
        let mut control = lock(&self.control);
        if *control == Mode::Paused {
            *control = Mode::Idle;
        }
    }

    fn release(&self, paused: bool) {
        {
            let mut control = lock(&self.control);
            if *control == Mode::Grouped {
                *control = if paused { Mode::Paused } else { Mode::Idle };
            }
        }
        let engine = lock(&self.engine);
        publish(self, &engine);
    }

    fn advance(&self, n: u64) -> Result<(), PhysicsError> {
        self.healthy()?;
        let mut engine = lock(&self.engine);
        match catch_unwind(AssertUnwindSafe(|| advance_steps(self, &mut engine, n))) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(self.fail_numerical(error)),
            Err(payload) => Err(self.fail(&*payload)),
        }
    }

    fn publish(&self) {
        let engine = lock(&self.engine);
        publish(self, &engine);
    }
}

/// Steps between drains of an engine's own event buffer.
const EVENT_DRAIN_STEPS: u64 = 256;

fn due_at<E: Engine>(engine: &E, at: f64) -> bool {
    // Half a step of tolerance absorbs the rounding of `steps * dt`.
    engine.time() >= at - 0.5 * engine.dt()
}

fn push_events<E: Engine>(shared: &Shared<E>, new: impl IntoIterator<Item = Event>) {
    let mut events = lock(&shared.events);
    events.extend(new);
    if events.len() > MAX_EVENTS {
        let excess = events.len() - MAX_EVENTS;
        events.drain(..excess);
        shared.dropped_events.fetch_add(excess, Ordering::AcqRel);
    }
}

fn drain_engine_events<E: Engine>(shared: &Shared<E>, engine: &mut E) {
    let mut new = Vec::new();
    engine.take_events(&mut new);
    if !new.is_empty() {
        push_events(shared, new);
    }
}

/// Apply one command at the current boundary and journal it. A failing
/// command is journaled with its error and flagged in its `COMMAND` event
/// (`b = 1`); it never panics the stepping thread.
fn apply<E: Engine>(shared: &Shared<E>, engine: &mut E, seq: u64, command: Command<E>) {
    let mut entry = JournalEntry {
        seq,
        label: command.label,
        requested_at: command.at,
        time: engine.time(),
        step: engine.steps(),
        error: None,
    };
    if let Err(e) = (command.apply)(engine) {
        shared.failed_commands.fetch_add(1, Ordering::AcqRel);
        entry.error = Some(e.to_string());
    }
    push_events(
        shared,
        [Event {
            t: entry.time,
            kind: event_kind::COMMAND,
            a: seq as u32,
            b: u32::from(entry.error.is_some()),
            pos: [0.0; 3],
            payload: [0.0; 2],
        }],
    );
    drain_engine_events(shared, engine);
    lock(&shared.journal).push(entry);
}

/// Apply every due command (FIFO among the due ones); returns the number of
/// steps until the earliest future command, if any.
fn apply_due<E: Engine>(shared: &Shared<E>, engine: &mut E) -> Option<u64> {
    if shared.pending.load(Ordering::Acquire) == 0 {
        return None;
    }
    let mut queue = lock(&shared.queue);
    let mut keep = VecDeque::with_capacity(queue.len());
    let mut next: Option<u64> = None;
    while let Some((seq, command)) = queue.pop_front() {
        match command.at {
            Some(at) if !due_at(engine, at) => {
                let steps = ((at - engine.time()) / engine.dt() - 0.5).ceil().max(1.0) as u64;
                next = Some(next.map_or(steps, |n| n.min(steps)));
                keep.push_back((seq, command));
            }
            _ => {
                apply(shared, engine, seq, command);
                shared.pending.fetch_sub(1, Ordering::AcqRel);
            }
        }
    }
    *queue = keep;
    next
}

fn advance_steps<E: Engine>(
    shared: &Shared<E>,
    engine: &mut E,
    n: u64,
) -> Result<(), PhysicsError> {
    let mut remaining = n;
    while remaining > 0 {
        let until = apply_due(shared, engine);
        let chunk = until.map_or(remaining, |u| u.min(remaining));
        // Sub-chunks bound the engine's own event buffer between drains.
        let mut left = chunk;
        while left > 0 {
            let k = left.min(EVENT_DRAIN_STEPS);
            engine.checked_step(k)?;
            drain_engine_events(shared, engine);
            left -= k;
        }
        remaining -= chunk;
    }
    Ok(())
}

fn publish<E: Engine>(shared: &Shared<E>, engine: &E) {
    let mut next = lock(&shared.spare).take().unwrap_or_else(|| Published {
        time: 0.0,
        step: 0,
        data: E::Published::default(),
    });
    next.time = engine.time();
    next.step = engine.steps();
    engine.publish(&mut next.data);
    let old = std::mem::replace(&mut *lock(&shared.published), Arc::new(next));
    // Reuse the old buffer when no reader still holds it.
    if let Ok(old) = Arc::try_unwrap(old) {
        *lock(&shared.spare) = Some(old);
    }
}

/// The size of the next sub-chunk: aims at a quarter of [`CHUNK_WALL`] at
/// the cost just measured, growing at most 2× per sub-chunk (so a step
/// suddenly made expensive — e.g. by a large `place` — overshoots the chunk
/// by at most one doubled sub-chunk).
pub(crate) fn next_sub_chunk(prev: u64, steps: u64, took: Duration) -> u64 {
    let per = (took.as_nanos() as f64 / steps.max(1) as f64).max(1.0);
    let ideal = (CHUNK_WALL.as_nanos() as f64 / 4.0 / per) as u64;
    ideal.clamp(1, prev.saturating_mul(2))
}

/// The background driver: advances whole steps so that simulated time tracks
/// `rate × wall time`, in chunks of about [`CHUNK_WALL`] of wall time,
/// publishing at most every [`PUBLISH_EVERY`]. A panic while stepping marks
/// the engine failed (status `"failed"`) instead of wedging it.
fn drive<E: Engine>(shared: Arc<Shared<E>>) {
    if let Err(payload) = catch_unwind(AssertUnwindSafe(|| drive_loop(&shared))) {
        shared.fail(&*payload);
    }
}

fn drive_loop<E: Engine>(shared: &Shared<E>) {
    let mut anchor: Option<(Instant, f64, f64)> = None; // (wall, sim, rate)
    let mut window = (Instant::now(), 0.0f64);
    let mut last_publish = Instant::now();
    loop {
        if shared.stop_flag.load(Ordering::Acquire) {
            return;
        }
        let rate = {
            let mut control = lock(&shared.control);
            loop {
                match *control {
                    Mode::Running { rate } => break rate,
                    Mode::Stopping => return,
                    Mode::Idle | Mode::Paused | Mode::Grouped => {
                        anchor = None;
                        control = shared.wake.wait(control).unwrap_or_else(|p| p.into_inner());
                    }
                }
            }
        };
        let mut engine = lock(&shared.engine);
        // pause()/group transfer waits on this lock. A previously sampled Running
        // mode cannot authorize work after that handoff has completed.
        if !matches!(*lock(&shared.control), Mode::Running { rate: current } if current == rate) {
            anchor = None;
            continue;
        }
        let now = Instant::now();
        let (wall0, sim0, rate0) = *anchor.get_or_insert((now, engine.time(), rate));
        if rate0 != rate {
            anchor = Some((now, engine.time(), rate));
            continue;
        }
        let target = sim0 + rate * now.duration_since(wall0).as_secs_f64();
        let dt = engine.dt();
        let behind = target - engine.time();
        if behind < dt {
            drop(engine);
            let wait = ((dt - behind) / rate).clamp(1e-4, CHUNK_WALL.as_secs_f64());
            let control = lock(&shared.control);
            if matches!(*control, Mode::Running { .. }) && !shared.stop_flag.load(Ordering::Acquire)
            {
                let _ = shared
                    .wake
                    .wait_timeout(control, Duration::from_secs_f64(wait));
            }
            continue;
        }
        let reset_lag = behind - dt > MAX_LAG_WALL * rate;
        if reset_lag {
            lock(&shared.stats).lag_resets += 1;
        }
        // Advance in sub-chunks sized from the cost just measured (starting
        // at one step every chunk, so a stale estimate never sizes a chunk),
        // and end the chunk once it has used its wall budget or the mode
        // left Running: pause/stop/observe wait at most about one chunk.
        let n = ((behind / dt) as u64).max(1);
        let start = Instant::now();
        let t_before = engine.time();
        let mut done = 0u64;
        let mut sub = 1u64;
        while done < n {
            let k = sub.min(n - done);
            let t0 = Instant::now();
            if let Err(error) = advance_steps(shared, &mut engine, k) {
                shared.fail_numerical(error);
                return;
            }
            done += k;
            sub = next_sub_chunk(sub, k, t0.elapsed());
            if start.elapsed() >= CHUNK_WALL
                || shared.stop_flag.load(Ordering::Acquire)
                || !matches!(*lock(&shared.control), Mode::Running { .. })
            {
                break;
            }
        }
        if last_publish.elapsed() >= PUBLISH_EVERY {
            publish(shared, &engine);
            last_publish = Instant::now();
        }
        if reset_lag {
            anchor = Some((Instant::now(), engine.time(), rate));
        }
        let advanced = engine.time() - t_before;
        drop(engine);
        window.1 += advanced;
        let span = window.0.elapsed().as_secs_f64();
        let achieved = if span >= 0.5 {
            let r = window.1 / span;
            window = (Instant::now(), 0.0);
            Some(r)
        } else {
            None
        };
        lock(&shared.stats).record(done, start.elapsed(), achieved);
    }
}
