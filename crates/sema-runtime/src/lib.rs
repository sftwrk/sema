//! sema-runtime: tier-0 tree-walking interpreter, prelude, and the model
//! engine abstraction (RUNTIME.md §1.3, §2.2). Milestone M-D.

mod agent;
mod agent_exec;
mod agent_parallel;
mod assure;
mod bounded_model_plan;
#[cfg(test)]
mod bounded_model_plan_tests;
mod bounded_verifier;
mod bridge_source;
mod budget;
mod builtin_types;
mod bytecode;
mod byteseq;
mod cabi;
mod calls;
mod capability;
mod cas_adapter;
mod circuit;
mod circuit_exec;
mod circuit_store;
mod clauses;
#[cfg(test)]
mod complete_value_validation_tests;
#[cfg_attr(
    all(feature = "no-journal", not(feature = "real-model")),
    allow(dead_code)
)]
mod config;
mod confined_fs;
mod construct;
mod dap;
#[cfg_attr(feature = "no-journal", allow(dead_code))]
mod debug_snapshot;
mod debug_web;
mod decimal;
mod decorator;
mod dict;
mod domains;
mod effect_demand;
mod effect_infer;
/// The built-in effect vocabulary moved into `sema-syntax` so it lives beside
/// the `EffectRow` representation whose entries it names. Re-exported under the
/// old path: every `crate::effects::…` and `sema_runtime::effects::…` use site
/// keeps resolving, and there is still exactly one table.
pub use sema_syntax::effect as effects;
mod engine;
mod env;
mod errors;
mod finite;
mod governor;
pub mod guidance;
mod interop;
mod interp;
#[cfg_attr(feature = "no-journal", allow(dead_code))]
mod journal;
mod jsbridge;
#[cfg_attr(feature = "no-journal", allow(dead_code))]
mod json;
mod latex;
mod lean;
mod ledger;
pub mod lint;
mod math_bridge;
mod multimodal;
mod native;
mod native_ops;
pub mod native_registry;
mod numfmt;
mod observation;
pub mod physics;
mod prelude;
mod pybridge;
mod realmodel;
mod repl;
mod replay;
mod replay_identity;
mod resolve;
mod return_inference;
mod rex;
mod run_lifecycle;
mod sandbox;
mod scheduler;
mod semantic;
mod service;
mod skills;
mod smt_adapter;
mod solver;
mod staged;
mod stdlib;
mod stream;
mod suites_rt;
mod tensor;
mod tensor_transform;
mod toml_codec;
mod tools;
mod trace;
mod trait_law;
mod typecheck;
mod util;
mod value;
mod visibility;
pub mod worktree;
mod yaml;

pub mod check;
pub mod kernel_check;
#[cfg_attr(feature = "no-journal", allow(dead_code))]
pub mod loader;
pub mod totality;
pub use bytecode::{
    vm_construct_coverage, ExecutionCoverage, ExecutionEngine, FunctionExecutionCoverage,
    VmConstructCoverage,
};
pub use circuit::{
    deliver_signal as deliver_circuit_signal, fork_project as fork_circuit_project,
    list_checkpoints as list_circuit_checkpoints, resume_project as resume_circuit_project,
    CircuitCheckpoint,
};
pub use circuit_store::{
    cancel_run as cancel_circuit_run, list_runs as list_circuit_runs, show_run as show_circuit_run,
};
pub use finite::{
    FiniteError, FiniteSetVal, TruthValue, MAX_FINITE_SET_ELEMENTS, MAX_POWER_SET_INPUT,
};
pub use typecheck::MemberCompletion;
pub use worktree::{WorkStatus, WorkTree, WorkUnit};

pub use assure::{
    run_assure, AssureBudgetReport, AssureReport, Grade, TestOutcome, TestReport,
    DEFAULT_ASSURE_GRADE, GRADE_NAMES, LAW_PROPERTY_PREFIX,
};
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
pub use lean::{inspect_lean_toolchain, LeanToolchainManifestReport};
pub use loader::{
    run_project, run_project_vm, run_project_vm_with_args, run_project_with_args, RunOutcome,
    Session, SessionCall,
};
pub use repl::run_repl;
pub use replay::{replay_project_against, run_evidence_digest, ReplayComparison, ReplayDigest};
pub use run_lifecycle::{
    anchor_journal_run, maintain_journal_runs, recover_quarantined_run, JournalAnchorReport,
    RunLifecycleOptions, RunLifecycleReport, DEFAULT_ORPHAN_GRACE_SECONDS,
    DEFAULT_RECOVERY_GRACE_SECONDS,
};
pub use value::{
    IntegerLimitError, RationalError, Value, MAX_EXACT_INTEGER_BITS,
    MAX_EXACT_INTEGER_DECIMAL_DIGITS,
};

/// Whether this binary can create run-journal evidence. Downstream crates must
/// query this runtime fact rather than their own feature set because Cargo can
/// enable `sema-runtime/no-journal` directly through dependency features.
pub const JOURNAL_AVAILABLE: bool = !cfg!(feature = "no-journal");

// Re-export so downstream (CLI) can reach the interpreter and diagnostics.
pub use check::Diagnostic;
