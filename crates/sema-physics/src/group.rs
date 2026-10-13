//! Engine groups (docs/PHYSICS.md §1.9): several engines advanced on one
//! shared simulated clock by one driver.
//!
//! The group advances in sync intervals of `dt_sync` seconds; each interval
//! advances member `i` by `dt_sync / dt_i` whole steps (an integer, checked
//! at construction), members in order. Members therefore stay lock-stepped:
//! after every interval they all sit at the same simulated time (when they
//! started at the same time), and a group run paused after `k` intervals
//! leaves every member bit-identical to advancing it `k · dt_sync / dt_i`
//! steps synchronously with the same commands. When the work per interval
//! exceeds the wall budget the whole group slows uniformly (the achieved rate
//! reports it); members never drift apart.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::engine::{
    lock, panic_message, Member, Mode, Stats, CHUNK_WALL, MAX_LAG_WALL, PUBLISH_EVERY,
};
use crate::PhysicsError;

/// Relative tolerance for `dt_sync` being a whole multiple of a member's dt.
const MULTIPLE_TOL: f64 = 1e-9;

#[derive(Default)]
struct DriverClock {
    anchor: Option<(Instant, f64, f64)>, // wall, simulated target, rate
    partial: f64,                        // at most one sync interval owed across pause/resume
}

struct Shared {
    members: Vec<Arc<dyn Member>>,
    names: Vec<String>,
    /// Steps per sync interval, per member.
    per_sync: Vec<u64>,
    dt_sync: f64,
    /// Intervals advanced by this group; the driver holds the lock for the
    /// chunk in flight (pause/step/observe wait for it).
    intervals: Mutex<u64>,
    control: Mutex<Mode>,
    clock: Mutex<DriverClock>,
    wake: Condvar,
    stats: Mutex<Stats>,
    stop_flag: AtomicBool,
    fault: Mutex<Option<String>>,
}

/// Several engines on one simulated clock.
pub struct Group {
    shared: Arc<Shared>,
    driver: Mutex<Option<JoinHandle<()>>>,
}

impl Group {
    /// `dt_sync`: the sync interval in seconds; `None` uses the largest member
    /// dt (which every other member dt must divide).
    pub fn new(
        members: Vec<(String, Arc<dyn Member>)>,
        dt_sync: Option<f64>,
    ) -> Result<Group, PhysicsError> {
        if members.is_empty() {
            return Err(PhysicsError::value(
                "a physics.group needs at least one member",
            ));
        }
        let dts: Vec<f64> = members.iter().map(|(_, m)| m.dt()).collect();
        let dt_sync = dt_sync.unwrap_or_else(|| dts.iter().copied().fold(0.0, f64::max));
        if !(dt_sync.is_finite() && dt_sync > 0.0) {
            return Err(PhysicsError::value(format!(
                "dt_sync must be a finite positive time, got {dt_sync} s"
            )));
        }
        let mut per_sync = Vec::with_capacity(members.len());
        for ((name, _), dt) in members.iter().zip(&dts) {
            let k = (dt_sync / dt).round();
            if k < 1.0 || ((k * dt) - dt_sync).abs() > MULTIPLE_TOL * dt_sync {
                return Err(PhysicsError::value(format!(
                    "dt_sync = {dt_sync} s must be a whole multiple of member `{name}`'s dt = {dt} s"
                )));
            }
            per_sync.push(k as u64);
        }
        let (names, members): (Vec<String>, Vec<Arc<dyn Member>>) = members.into_iter().unzip();
        Ok(Group {
            shared: Arc::new(Shared {
                members,
                names,
                per_sync,
                dt_sync,
                intervals: Mutex::new(0),
                control: Mutex::new(Mode::Idle),
                clock: Mutex::new(DriverClock::default()),
                wake: Condvar::new(),
                stats: Mutex::new(Stats::default()),
                stop_flag: AtomicBool::new(false),
                fault: Mutex::new(None),
            }),
            driver: Mutex::new(None),
        })
    }

    pub fn dt_sync(&self) -> f64 {
        self.shared.dt_sync
    }

    pub fn names(&self) -> &[String] {
        &self.shared.names
    }

    /// `"idle" | "running" | "paused" | "failed"`.
    pub fn status(&self) -> &'static str {
        if lock(&self.shared.fault).is_some() {
            return "failed";
        }
        match *lock(&self.shared.control) {
            Mode::Running { .. } => "running",
            Mode::Paused => "paused",
            _ => "idle",
        }
    }

    fn healthy(&self) -> Result<(), PhysicsError> {
        match lock(&self.shared.fault).as_ref() {
            Some(msg) => Err(PhysicsError::state(format!(
                "the group failed while stepping: {msg}"
            ))),
            None => Ok(()),
        }
    }

    /// Synchronously advance `n` sync intervals, lock-step.
    pub fn step(&self, n: u64) -> Result<(), PhysicsError> {
        self.healthy()?;
        if matches!(*lock(&self.shared.control), Mode::Running { .. }) {
            return Err(PhysicsError::state("the group is running in the background; pause() or stop() it before step()/advance()"));
        }
        let mut intervals = lock(&self.shared.intervals);
        let paused = join_all(&self.shared)?;
        let start = Instant::now();
        let mut result = Ok(());
        for _ in 0..n {
            if let Err(e) = interval(&self.shared) {
                result = Err(e);
                break;
            }
            *intervals += 1;
        }
        release_all(&self.shared.members, &paused);
        if n > 0 {
            lock(&self.shared.stats).record(n, start.elapsed(), None);
        }
        result
    }

    /// Synchronously advance `round(duration / dt_sync)` intervals; returns
    /// the count.
    pub fn advance(&self, duration: f64) -> Result<u64, PhysicsError> {
        if !(duration.is_finite() && duration >= 0.0) {
            return Err(PhysicsError::value(format!(
                "advance duration must be finite and non-negative, got {duration} s"
            )));
        }
        let n = (duration / self.shared.dt_sync).round() as u64;
        self.step(n)?;
        Ok(n)
    }

    /// Start (or retarget) the shared driver at `rate` simulated seconds per
    /// wall second. Every member must be idle or paused (not running on its
    /// own, not in another running group); while the group runs, members
    /// report status `"grouped"` and their commands queue for the next
    /// boundary.
    pub fn run(&self, rate: f64) -> Result<(), PhysicsError> {
        if !(rate.is_finite() && rate > 0.0) {
            return Err(PhysicsError::value(format!(
                "run rate must be a finite positive sim-per-wall ratio, got {rate}"
            )));
        }
        self.healthy()?;
        {
            // Lock order: intervals, then control (as the driver takes them).
            let intervals = lock(&self.shared.intervals);
            let mut control = lock(&self.shared.control);
            if !matches!(*control, Mode::Running { .. }) {
                join_all(&self.shared)?;
            }
            let mut clock = lock(&self.shared.clock);
            if !matches!(*control, Mode::Running { rate: old } if old == rate) {
                let now = Instant::now();
                let sim = *intervals as f64 * self.shared.dt_sync;
                if let Some((wall0, sim0, rate0)) = clock.anchor.take() {
                    clock.partial = (sim0 + rate0 * now.duration_since(wall0).as_secs_f64() - sim)
                        .clamp(0.0, self.shared.dt_sync);
                }
                clock.anchor = Some((now, sim + clock.partial, rate));
                clock.partial = 0.0;
            }
            *control = Mode::Running { rate };
        }
        self.shared.wake.notify_all();
        let mut driver = lock(&self.driver);
        if driver.is_none() {
            self.shared.stop_flag.store(false, Ordering::Release);
            let shared = Arc::clone(&self.shared);
            let handle = std::thread::Builder::new()
                .name("sema-physics-group".into())
                .spawn(move || drive(shared))
                .map_err(|e| {
                    PhysicsError::state(format!("cannot start the group driver thread: {e}"))
                })?;
            *driver = Some(handle);
        }
        Ok(())
    }

    /// Suspend the driver at the next interval boundary (blocks until it
    /// has) and hand the members back, paused.
    pub fn pause(&self) {
        let was_running = {
            let mut control = lock(&self.shared.control);
            let running = matches!(*control, Mode::Running { .. });
            if running {
                *control = Mode::Paused;
            }
            running
        };
        self.shared.wake.notify_all();
        // Taking the intervals lock waits out the chunk in flight.
        let intervals = lock(&self.shared.intervals);
        if was_running {
            let mut clock = lock(&self.shared.clock);
            if let Some((wall0, sim0, rate0)) = clock.anchor.take() {
                let sim = *intervals as f64 * self.shared.dt_sync;
                clock.partial = (sim0 + rate0 * wall0.elapsed().as_secs_f64() - sim)
                    .clamp(0.0, self.shared.dt_sync);
            }
            for m in &self.shared.members {
                m.release(true);
            }
        }
    }

    /// Stop and join the driver thread; members are handed back idle.
    pub fn stop(&self) {
        let previous = {
            let mut control = lock(&self.shared.control);
            std::mem::replace(&mut *control, Mode::Stopping)
        };
        self.shared.stop_flag.store(true, Ordering::Release);
        self.shared.wake.notify_all();
        if let Some(handle) = lock(&self.driver).take() {
            let _ = handle.join();
        }
        *lock(&self.shared.control) = Mode::Idle;
        *lock(&self.shared.clock) = DriverClock::default();
        match previous {
            Mode::Running { .. } => {
                for m in &self.shared.members {
                    m.release(false);
                }
            }
            // Handed back paused by `pause()`: stopping the group idles them.
            Mode::Paused => {
                for m in &self.shared.members {
                    m.idle_if_paused();
                }
            }
            _ => {}
        }
    }

    /// `intervals`, `dt_sync`, `time` (the earliest member time), `skew`
    /// (latest − earliest member time), `achieved_rate`,
    /// `wall_ms_per_interval`, `lag_resets`, `members`, and per member
    /// `time.<name>` / `steps.<name>` — read at one interval boundary.
    pub fn observe(&self) -> Vec<(String, f64)> {
        let stats = *lock(&self.shared.stats);
        let intervals = lock(&self.shared.intervals);
        // Member times on the group clock: whole sync intervals of `dt_sync`
        // plus any fraction from stepping a member alone. Each member's own
        // clock multiplies its unit-converted dt, whose rounding would report
        // a spurious ~1e-17 s skew for lock-stepped members (PHYSICS.md: 0 for
        // members created together).
        let times: Vec<f64> = self
            .shared
            .members
            .iter()
            .zip(&self.shared.per_sync)
            .map(|(m, per_sync)| m.steps() as f64 / *per_sync as f64 * self.shared.dt_sync)
            .collect();
        let lo = times.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mut out = vec![
            ("intervals".to_string(), *intervals as f64),
            ("dt_sync".to_string(), self.shared.dt_sync),
            ("time".to_string(), lo),
            ("skew".to_string(), hi - lo),
            ("achieved_rate".to_string(), stats.achieved_rate),
            ("wall_ms_per_interval".to_string(), stats.ns_per_step * 1e-6),
            ("lag_resets".to_string(), stats.lag_resets as f64),
            ("members".to_string(), self.shared.members.len() as f64),
        ];
        for ((name, m), t) in self
            .shared
            .names
            .iter()
            .zip(&self.shared.members)
            .zip(&times)
        {
            out.push((format!("time.{name}"), *t));
            out.push((format!("steps.{name}"), m.steps() as f64));
        }
        out
    }
}

impl Drop for Group {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Join every member (all or none); returns each one's paused flag.
fn join_all(shared: &Shared) -> Result<Vec<bool>, PhysicsError> {
    let mut paused = Vec::with_capacity(shared.members.len());
    for (name, m) in shared.names.iter().zip(&shared.members) {
        match m.join() {
            Ok(p) => paused.push(p),
            Err(e) => {
                release_all(&shared.members[..paused.len()], &paused);
                return Err(PhysicsError {
                    kind: e.kind,
                    message: format!("group member `{name}`: {}", e.message),
                });
            }
        }
    }
    Ok(paused)
}

fn release_all(members: &[Arc<dyn Member>], paused: &[bool]) {
    for (m, p) in members.iter().zip(paused) {
        m.release(*p);
    }
}

/// One sync interval: every member advances its steps, in member order.
fn interval(shared: &Shared) -> Result<(), PhysicsError> {
    for ((name, m), k) in shared
        .names
        .iter()
        .zip(&shared.members)
        .zip(&shared.per_sync)
    {
        m.advance(*k).map_err(|e| PhysicsError {
            kind: e.kind,
            message: format!("group member `{name}`: {}", e.message),
        })?;
    }
    Ok(())
}

fn drive(shared: Arc<Shared>) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| drive_loop(&shared)));
    let failure = match result {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e.message),
        Err(payload) => Some(panic_message(&*payload)),
    };
    if let Some(msg) = failure {
        *lock(&shared.fault) = Some(msg);
        *lock(&shared.control) = Mode::Idle;
        for m in &shared.members {
            m.release(false);
        }
    }
}

fn drive_loop(shared: &Shared) -> Result<(), PhysicsError> {
    let mut window = (Instant::now(), 0.0f64);
    let mut last_publish = Instant::now();
    let dt = shared.dt_sync;
    loop {
        if shared.stop_flag.load(Ordering::Acquire) {
            return Ok(());
        }
        let rate = {
            let mut control = lock(&shared.control);
            loop {
                match *control {
                    Mode::Running { rate } => break rate,
                    Mode::Stopping => return Ok(()),
                    _ => {
                        control = shared.wake.wait(control).unwrap_or_else(|p| p.into_inner());
                    }
                }
            }
        };
        let mut intervals = lock(&shared.intervals);
        let clock = *intervals as f64 * dt;
        if !matches!(*lock(&shared.control), Mode::Running { rate: current } if current == rate) {
            continue;
        }
        let now = Instant::now();
        let mut schedule = lock(&shared.clock);
        let (wall0, sim0, rate0) = *schedule.anchor.get_or_insert((now, clock, rate));
        if rate0 != rate {
            // run() retargeted after this loop sampled the control state.
            drop(schedule);
            drop(intervals);
            continue;
        }
        let target = sim0 + rate * now.duration_since(wall0).as_secs_f64();
        let behind = target - clock;
        if behind < dt {
            drop(schedule);
            drop(intervals);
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
        // One normally due interval is quantization, not scheduling lag.
        let reset_lag = behind - dt > MAX_LAG_WALL * rate;
        if reset_lag {
            lock(&shared.stats).lag_resets += 1;
        }
        drop(schedule);
        // Whole intervals until the wall budget is used or the mode leaves
        // Running; one interval is the unit, so members never split.
        let n = ((behind / dt) as u64).max(1);
        let start = Instant::now();
        let mut done = 0u64;
        while done < n {
            interval(shared)?;
            *intervals += 1;
            done += 1;
            if start.elapsed() >= CHUNK_WALL
                || shared.stop_flag.load(Ordering::Acquire)
                || !matches!(*lock(&shared.control), Mode::Running { .. })
            {
                break;
            }
        }
        if reset_lag {
            // Re-anchor to the interval actually completed, not the pre-step clock.
            lock(&shared.clock).anchor = Some((Instant::now(), *intervals as f64 * dt, rate));
        }
        if last_publish.elapsed() >= PUBLISH_EVERY {
            for m in &shared.members {
                m.publish();
            }
            last_publish = Instant::now();
        }
        drop(intervals);
        window.1 += done as f64 * dt;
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
