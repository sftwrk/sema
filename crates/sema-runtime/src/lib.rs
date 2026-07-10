//! sema-runtime: tier-0 tree-walking interpreter, prelude, and the model
//! engine abstraction (RUNTIME.md §1.3, §2.2). Milestone M-D.

mod agent;
mod agent_exec;
mod agent_parallel;
mod assure;
mod bytecode;
mod cabi;
mod calls;
mod capability;
mod circuit;
mod circuit_exec;
mod circuit_store;
mod config;
mod construct;
mod dap;
mod decorator;
mod engine;
mod env;
mod errors;
mod governor;
mod interop;
mod interp;
mod journal;
mod jsbridge;
mod json;
mod ledger;
mod math_bridge;
mod multimodal;
mod native;
mod native_ops;
mod numfmt;
mod prelude;
mod pybridge;
mod realmodel;
mod repl;
mod rex;
mod sandbox;
mod scheduler;
mod semantic;
mod skills;
mod solver;
mod staged;
mod stdlib;
mod stream;
mod suites_rt;
mod tensor;
mod tools;
mod trace;
mod typecheck;
mod util;
mod value;
pub mod worktree;
mod yaml;

pub mod check;
pub mod loader;
pub use circuit::resume_project as resume_circuit_project;
pub use circuit_store::{
    cancel_run as cancel_circuit_run, list_runs as list_circuit_runs, show_run as show_circuit_run,
};
pub use worktree::{WorkStatus, WorkTree, WorkUnit};

pub use assure::{run_assure, AssureReport};
pub use dap::run_dap;
pub use loader::{run_project, run_project_vm, RunOutcome, Session, SessionCall};
pub use repl::run_repl;

// Re-export so downstream (CLI) can reach the interpreter and diagnostics.
pub use check::Diagnostic;
