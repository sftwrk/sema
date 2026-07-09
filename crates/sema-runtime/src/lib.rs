//! sema-runtime: tier-0 tree-walking interpreter, prelude, and the model
//! engine abstraction (RUNTIME.md §1.3, §2.2). Milestone M-D.

mod bytecode;
mod calls;
mod assure;
mod capability;
mod config;
mod construct;
mod dap;
mod decorator;
mod engine;
mod env;
mod errors;
mod governor;
mod sandbox;
mod cabi;
mod interop;
mod interp;
mod jsbridge;
mod journal;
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
mod scheduler;
mod solver;
mod semantic;
mod skills;
mod stdlib;
mod stream;
mod suites_rt;
mod tools;
mod trace;
mod tensor;
mod typecheck;
mod util;
mod value;

pub mod check;
pub mod loader;

pub use loader::{run_project, run_project_vm, RunOutcome, Session};
pub use repl::run_repl;
pub use dap::run_dap;
pub use assure::{run_assure, AssureReport};

// Re-export so downstream (CLI) can reach the interpreter and diagnostics.
pub use check::Diagnostic;
