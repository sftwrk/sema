//! Native physics engines for Sema's `import physics` (decision D160,
//! docs/PHYSICS.md). Pure Rust + rayon; Sema states the law (an f64-lane
//! `equation` compiled by `sema-kernel`), the engines own the schedule.
//!
//! - [`engine`]: the common machinery — [`Runner`] (synchronous `step`,
//!   background `run` at a sim/wall rate, `pause`/`stop`, double-buffered
//!   published state, queued fallible commands with a journal).
//! - [`group`]: several engines advanced lock-step on one simulated clock
//!   by one driver.
//! - [`frame`]: the binary snapshot frame + multi-frame container and their
//!   reference decoders.
//! - [`network`]: B2 coupled-cell ODE networks (Heun/RK4, gap-junction
//!   diffusive coupling, per-cell parameters, integrated outputs).
//! - [`particles`]: B1 particles (cell lists, Brownian/Langevin/Verlet,
//!   symbolic pair forces, Doi reactions, Markov states, motor tracks).
//! - [`field`]: B3 explicit FTCS diffusion on a 3-D grid (Dirichlet masks,
//!   point/volume sources, sampling, slices, downsampled export).
//!
//! Determinism: every engine here is bit-reproducible for a given initial
//! state and command journal, *independent of the thread count*: parallel
//! loops write disjoint outputs from read-only inputs, and every reduction
//! (observables, totals) runs sequentially in a fixed order.

pub mod engine;
pub mod field;
pub mod frame;
pub mod group;
pub mod network;
pub mod particles;
pub mod pool;

pub use engine::{Command, Engine, JournalEntry, Member, Published, Runner};
pub use group::Group;

/// Engine size cap (docs/PHYSICS.md §1.10): at most this many f64 state
/// values per engine — network `count × (states + params)`, field
/// `voxels × species` — so a typo'd size is a `ValueError`, not an abort or a
/// runaway allocation (2²⁷ values = 1 GiB of f64).
pub const MAX_STATE_VALUES: usize = 1 << 27;
/// Particle-count cap per particles engine (docs/PHYSICS.md §1.10).
pub const MAX_PARTICLES: usize = 1 << 24;

/// `a × b` within `cap`, or a `ValueError` naming `what` (checked
/// multiplication: an overflowing size is over the cap, never a panic).
pub fn check_size(what: &str, a: usize, b: usize, cap: usize) -> Result<usize, PhysicsError> {
    match a.checked_mul(b) {
        Some(n) if n <= cap => Ok(n),
        _ => Err(PhysicsError::value(format!(
            "{what} = {a} × {b} exceeds the engine size limit of {cap} values"
        ))),
    }
}
pub use frame::{Channel, ChannelData, DType, EngineKind, Event, Frame, FrameError};

/// A typed engine error; `kind` is the Sema error kind it surfaces as.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PhysicsError {
    pub kind: &'static str,
    pub message: String,
}

impl PhysicsError {
    pub fn value(message: impl Into<String>) -> PhysicsError {
        PhysicsError {
            kind: "ValueError",
            message: message.into(),
        }
    }

    pub fn state(message: impl Into<String>) -> PhysicsError {
        PhysicsError {
            kind: "PhysicsError",
            message: message.into(),
        }
    }

    /// A numerical-stability violation (FTCS `dt > dx²/(6D)`).
    pub fn stability(message: impl Into<String>) -> PhysicsError {
        PhysicsError {
            kind: "StabilityError",
            message: message.into(),
        }
    }
}

impl std::fmt::Display for PhysicsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}

impl std::error::Error for PhysicsError {}

/// Cells/voxels per parallel task below which a loop runs sequentially
/// (results are identical either way).
pub(crate) const MIN_PARALLEL: usize = 64;
