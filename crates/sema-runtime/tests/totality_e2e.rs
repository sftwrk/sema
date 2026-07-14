//! §3.6 certified totality — load/check parity and fail-closed runtime
//! behavior. `sema run` must reject exactly the claims `sema check` rejects,
//! a verified claim must execute as a statically-discharged no-op (never a
//! NameError on `total`), and live patches must not be able to smuggle or
//! stale-ify a claim.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Build + run a project; return the main-result-or-error.
fn run(toml: &str, main: &str) -> Result<String, String> {
    let mut h = DefaultHasher::new();
    (toml, main).hash(&mut h);
    let uniq = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("totality")
        .join(format!("p{:x}_{uniq}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), main).unwrap();
    fs::write(root.join("sema.toml"), toml).unwrap();
    sema_runtime::run_project(&root).map(|outcome| outcome.main_result.display())
}

const PLAIN: &str = "[package]\nname = \"tot\"\n";
const LIVE: &str = "[package]\nname = \"tot\"\n[heal]\napply = \"live\"\n";

const TOTAL_KERNEL: &str = "\
def mean_floor(xs: list[int]) -> int !{}:
    require len(xs) > 0
    ensure total
    return sum(xs) // len(xs)

def main() -> int !{}:
    return mean_floor([3, 4, 8])
";

#[test]
fn verified_claim_runs_and_returns() {
    // The claim is statically discharged: no NameError on `total`, and the
    // require gate still enforces the declared domain at the boundary.
    let result = run(PLAIN, TOTAL_KERNEL);
    assert_eq!(result.unwrap(), "5");
}

#[test]
fn unverifiable_claim_is_a_load_error_matching_check() {
    // `sema run` rejects at load exactly what `sema check` rejects: the
    // unguarded divisor never executes.
    let bad = "\
def mean_floor(xs: list[int]) -> int !{}:
    ensure total
    return sum(xs) // len(xs)

def main() -> int !{}:
    return mean_floor([3, 4, 8])
";
    let err = run(PLAIN, bad).unwrap_err();
    assert!(
        err.contains("divisor"),
        "load must fail with the checker's divisor message, got: {err}"
    );
}

#[test]
fn require_domain_still_enforced_on_total_def() {
    // Totality is a claim over the require-refined domain — outside it the
    // boundary contract still rejects loudly.
    let main = "\
def mean_floor(xs: list[int]) -> int !{}:
    require len(xs) > 0
    ensure total
    return sum(xs) // len(xs)

def main() -> int !{}:
    return mean_floor([])
";
    let err = run(PLAIN, main).unwrap_err();
    assert!(
        err.contains("require") || err.contains("ContractViolation"),
        "{err}"
    );
}

#[test]
fn live_patch_cannot_claim_totality() {
    let main = "\
def v() -> int !{}:
    return 1

def main() -> int !{code.patch}:
    code.hotpatch(\"def v() -> int !{}:\\n    ensure total\\n    return 2\")
    return v()
";
    let err = run(LIVE, main).unwrap_err();
    assert!(
        err.contains("cannot be claimed by a live patch"),
        "patch with a claim must be rejected, got: {err}"
    );
}

#[test]
fn live_patch_stales_module_claims_fail_closed() {
    // Patching ANY def in the module invalidates the module's verified set:
    // the sibling total def's next call fails closed instead of trusting a
    // stale proof (its callees might be the patched body).
    let main = "\
def helper() -> int !{}:
    return 1

def kernel(n: int) -> int !{}:
    ensure total
    return n * 2

def main() -> int !{code.patch}:
    before = kernel(1)
    code.hotpatch(\"def helper() -> int !{}:\\n    return 3\")
    return kernel(before)
";
    let err = run(LIVE, main).unwrap_err();
    assert!(
        err.contains("without load-time verification"),
        "stale claim must fail closed, got: {err}"
    );
}
