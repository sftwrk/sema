//! Advice from actual dispatch coverage, not estimated latency or inferred I/O.
//!
//! This runs only when a caller supplies completed execution coverage. Static
//! indexing never executes a program to obtain this evidence.

use crate::ExecutionCoverage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RuntimeAdvice {
    pub code: &'static str,
    pub module: String,
    pub function: String,
    pub observed_dispatches: u64,
    pub evidence: &'static str,
    pub interpreter_only_reason: Option<String>,
    pub message: &'static str,
}

/// Report frequent dispatch boundaries; counts alone do not establish a hotspot.
/// Dispatch attempts can include failures handled by the successfully returned run.
pub fn analyze_execution(coverage: &ExecutionCoverage, minimum_calls: u64) -> Vec<RuntimeAdvice> {
    assert!(
        minimum_calls > 0,
        "runtime guidance requires a positive dispatch threshold"
    );
    let mut advice = Vec::new();
    for function in &coverage.functions {
        if coverage.vm_requested
            && function.vm_fallback_calls >= minimum_calls
            && function.interpreter_only_reason.is_some()
        {
            advice.push(RuntimeAdvice {
                code: "RUN001",
                module: function.module.clone(),
                function: function.function.clone(),
                observed_dispatches: function.vm_fallback_calls,
                evidence: "measured tree-walker callable dispatch attempts with VM requested",
                interpreter_only_reason: function.interpreter_only_reason.clone(),
                message: "This callable repeatedly used an interpreter fallback. Measure wall time before optimizing; inspect the recorded unsupported construct. For eligible pure numerical work consider a native equation kernel. Do not remove contracts or authority checks merely to force bytecode.",
            });
        }
        if function.model_calls >= minimum_calls {
            advice.push(RuntimeAdvice {
                code: "RUN002",
                module: function.module.clone(),
                function: function.function.clone(),
                observed_dispatches: function.model_calls,
                evidence: "measured model-backed callable dispatch attempts, not provider requests or token usage",
                interpreter_only_reason: None,
                message: "This model-backed callable was dispatched repeatedly. Review whether independent work can use batching and whether an explicit cache preserves input identity, freshness and authority. These counts do not prove duplicate requests, latency, cost or a safe optimization.",
            });
        }
        if function.foreign_calls >= minimum_calls {
            advice.push(RuntimeAdvice {
                code: "RUN003",
                module: function.module.clone(),
                function: function.function.clone(),
                observed_dispatches: function.foreign_calls,
                evidence: "measured foreign callable dispatch attempts, not process launches or I/O operations",
                interpreter_only_reason: None,
                message: "This foreign callable was dispatched repeatedly. Profile the bridge boundary and consider a bounded batched API when ordering, errors and isolation semantics permit it. Counts alone do not establish bridge overhead or justify weakening confinement.",
            });
        }
    }
    advice
}
