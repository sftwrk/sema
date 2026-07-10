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
mod debug_snapshot;
mod debug_web;
mod decorator;
mod dict;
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
pub mod native_registry;
mod native_ops;
mod numfmt;
mod prelude;
mod pybridge;
mod realmodel;
mod repl;
mod replay;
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
pub use debug_web::{debug_run_project, latest_debug_run, serve_debug_run};
pub use dict::{
    DictKeyError, DictVal, MAX_DICT_ENTRIES, MAX_DICT_KEY_BYTES, MAX_DICT_KEY_DEPTH,
    MAX_DICT_KEY_NODES, MAX_DICT_KEY_STRING_BYTES, MAX_DICT_RETAINED_KEY_BYTES,
    MAX_DICT_RETAINED_KEY_NODES,
};
pub use json::{
    parse as parse_json, parse_with_limits as parse_json_with_limits, try_to_json as encode_json,
    try_to_json_with_limits as encode_json_with_limits, JsonEncodeError, JsonLimits,
};
pub use loader::{run_project, run_project_vm, RunOutcome, Session, SessionCall};
pub use repl::run_repl;
pub use replay::{replay_project_against, run_evidence_digest, ReplayComparison, ReplayDigest};
pub use value::{
    IntegerLimitError, RationalError, Value, MAX_EXACT_INTEGER_BITS,
    MAX_EXACT_INTEGER_DECIMAL_DIGITS,
};

// Re-export so downstream (CLI) can reach the interpreter and diagnostics.
pub use check::Diagnostic;
