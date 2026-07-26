//! Oracle-interpreter policy shared by every differential-oracle test in this
//! crate.
//!
//! Upstream oracles run under the interpreter an operator names through
//! `SEMA_<AREA>_PYTHON` or `SEMA_PYTHON`. There is deliberately **no
//! compiled-in default path**: a parity result only means something when the
//! operator can name the exact interpreter that produced it, and a path baked
//! into the test binary silently binds whatever happens to sit at that location
//! on one developer's machine. (This module exists because the previous
//! fallback was a `CARGO_MANIFEST_DIR`-relative virtualenv path that climbed
//! *out* of the repository, so every clone's oracle lane depended on the
//! layout of one laptop's parent directory.)
//!
//! Three outcomes, and why each is what it is:
//!
//! * **Configured and usable** — run the gate at full strength.
//! * **Configured but unusable** (missing package, broken install, dead path) —
//!   FAIL, naming the interpreter, the variable that selected it, and the
//!   Python error verbatim. Naming an interpreter is a promise; a broken
//!   promise must never read as an absent one, or a silently degraded lane
//!   stays green forever.
//! * **Unconfigured** — SKIP, printing the variable to set. An unconfigured
//!   machine has no authorized oracle, and reporting that as a parity defect
//!   would be a lie. `SEMA_REQUIRE_PYTHON_PARITY=1` turns the skip itself into
//!   a failure, which is how the release gate refuses to accept one.
//!
//! CI exports `SEMA_PYTHON` from a locked `uv sync`
//! (`.github/workflows/release-gate.yml`) and additionally sets
//! `SEMA_REQUIRE_PYTHON_PARITY=1` for the scientific gate
//! (`scripts/run_scientific_release_gates.sh`), so the release lane always
//! takes the configured branch and runs every oracle at full strength.
//!
//! This mirrors the Z3 policy in `smt.rs` / `sema_math::smt`, so the repository
//! has one idiom for "operator-authorized upstream", not two.

// Each test binary links only the part of this module it needs.
#![allow(dead_code)]

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;

/// Interpreter override consulted for every area, after the area's own variable.
pub const FALLBACK_PYTHON_VAR: &str = "SEMA_PYTHON";

/// Set to `1` to turn an unconfigured machine's skip into a hard failure.
pub const REQUIRE_PARITY_VAR: &str = "SEMA_REQUIRE_PYTHON_PARITY";

/// Which interpreter the operator authorized for a gate, if any.
pub enum OracleChoice {
    /// `variable` named `python`; use exactly that interpreter or fail loudly.
    Configured {
        python: OsString,
        variable: &'static str,
    },
    /// No override is set, so no interpreter is authorized for this gate.
    Unconfigured { area_var: Option<&'static str> },
}

/// Resolve the operator-authorized interpreter for one gate.
///
/// `area_var` is the area-specific override (`SEMA_AD_PYTHON`, …) and takes
/// precedence over [`FALLBACK_PYTHON_VAR`]. Nothing else is consulted: no
/// `PATH` search, no repository-relative virtualenv, no guessing.
pub fn oracle_python(area_var: Option<&'static str>) -> OracleChoice {
    for variable in area_var.into_iter().chain([FALLBACK_PYTHON_VAR]) {
        if let Some(python) = std::env::var_os(variable) {
            return OracleChoice::Configured { python, variable };
        }
    }
    OracleChoice::Unconfigured { area_var }
}

/// Whether the operator demands parity evidence, which makes a skip a failure.
pub fn require_parity() -> bool {
    std::env::var_os(REQUIRE_PARITY_VAR).is_some_and(|value| value == "1")
}

/// The one-line cause to print, or assert on, when nothing is configured.
pub fn unconfigured_cause(area_var: Option<&'static str>) -> String {
    let names = match area_var {
        Some(area) => format!("{area} or {FALLBACK_PYTHON_VAR}"),
        None => FALLBACK_PYTHON_VAR.to_string(),
    };
    format!("no oracle interpreter configured; set {names} to a python3 that can run this gate")
}

/// Resolve the authorized interpreter, or explain on stderr why this gate has
/// none.
///
/// This is the entry point every gate uses. `None` means "unconfigured" and
/// leaves the caller's own skip/require handling in charge — the cause has
/// already been printed, so no call site has to reinvent the wording. A
/// configured-but-unusable interpreter never reaches the caller: it panics
/// inside [`OracleChoice::require_modules`].
pub fn oracle_python_or_explain(
    area_var: Option<&'static str>,
    modules: &[&str],
) -> Option<OsString> {
    let choice = oracle_python(area_var);
    if matches!(choice, OracleChoice::Unconfigured { .. }) {
        eprintln!("skipped: {}", unconfigured_cause(area_var));
    }
    choice.require_modules(modules)
}

/// Renders the interpreter and the variable that selected it, for any message
/// about an oracle subprocess. Keeps a failure attributable to a decision an
/// operator made rather than to an anonymous `python3`.
pub fn oracle_origin(python: &OsStr, variable: &str) -> String {
    format!(
        "python={} selected_by={variable}",
        Path::new(python).display()
    )
}

impl OracleChoice {
    /// Bind the authorized interpreter once it proves it can run this gate's
    /// oracle, or report that no interpreter was authorized.
    ///
    /// `modules` are the third-party packages the oracle script imports. The
    /// probe imports each one *and reads its `__version__`*, which is exactly
    /// what the oracle scripts print as evidence: an installed-but-broken
    /// package (a `torch` that has lost `__version__`) is caught here, named,
    /// instead of surfacing later as an unattributed traceback from inside a
    /// Python heredoc.
    ///
    /// Panics when a configured interpreter cannot satisfy `modules`. Returns
    /// `None` only when nothing was configured, so a caller with its own skip
    /// wording keeps it.
    pub fn require_modules(self, modules: &[&str]) -> Option<OsString> {
        let Self::Configured { python, variable } = self else {
            return None;
        };
        if let Err(error) = probe(&python, modules) {
            panic!(
                "oracle interpreter unusable: {} modules={modules:?}\n{error}",
                oracle_origin(&python, variable)
            );
        }
        Some(python)
    }
}

/// Runs the import/version preflight, returning the interpreter's own error.
///
/// The Python error is never swallowed: it is the actionable half of the
/// message, and the caller supplies the other half (path and variable).
fn probe(python: &OsStr, modules: &[&str]) -> Result<(), String> {
    let mut script = String::from("import sys\nsys.stdout.write(sys.version)\n");
    for module in modules {
        script.push_str(&format!("import {module}\n{module}.__version__\n"));
    }
    let output = Command::new(python)
        .args(["-c", script.as_str()])
        .output()
        .map_err(|error| format!("spawn failed: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// Bind the operator-authorized oracle interpreter, or skip this test.
///
/// Mirrors `solver_or_skip!` in `smt.rs`: skipping is keyed on nothing being
/// configured, a configured-but-unusable interpreter still fails hard, and
/// `SEMA_REQUIRE_PYTHON_PARITY=1` refuses the skip.
#[allow(unused_macros)] // Gates with their own SKIP evidence line call the fns directly.
macro_rules! oracle_or_skip {
    ($area:expr, $modules:expr) => {{
        let area: ::core::option::Option<&'static str> = $area;
        match crate::common::oracle_python_or_explain(area, $modules) {
            ::core::option::Option::Some(python) => python,
            ::core::option::Option::None => {
                assert!(
                    !crate::common::require_parity(),
                    "{}",
                    crate::common::unconfigured_cause(area)
                );
                return;
            }
        }
    }};
}
