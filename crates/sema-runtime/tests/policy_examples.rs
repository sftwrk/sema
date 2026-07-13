//! Policy `examples:` blocks are verified at load (§5.8) — direct-effect
//! deny/allow examples must be consistent with the policy, not decorative.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("polex{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn consistent_deny_example_loads() {
    // Policy forbids code.exec; a deny-example of code.exec is consistent.
    let r = run("policy P:\n    forbid:\n        code.exec\n    examples:\n        deny:\n            code.exec(\"x\")\n\ndef main() -> str !{}:\n    return \"ok\"\n");
    assert_eq!(r.unwrap(), "ok");
}

#[test]
fn contradictory_deny_example_errors() {
    // Policy allows model.invoke, but a deny-example claims it is denied — caught.
    let err = run("policy P:\n    allow:\n        model.invoke\n    examples:\n        deny:\n            model.invoke(\"x\")\n\ndef main() -> None !{}:\n    pass\n").unwrap_err();
    assert!(
        err.contains("example claims `deny") && err.contains("model.invoke"),
        "{err}"
    );
}

#[test]
fn function_call_example_is_skipped_not_flagged() {
    // An allow-example that calls a user function (not a direct effect) is not
    // falsely flagged — it needs effect inference, left for a later pass.
    let r = run("policy P:\n    allow:\n        model.invoke\n    examples:\n        allow:\n            helper(\"x\")\n\ndef helper(s: str) -> str !{}:\n    return s\n\ndef main() -> str !{}:\n    return \"ok\"\n");
    assert_eq!(r.unwrap(), "ok");
}

#[test]
fn matching_exact_scoped_allow_example_loads() {
    let r = run("policy P:\n    allow:\n        ffi.call(\"numpy.fft.rfft\")\n    examples:\n        allow:\n            ffi.call(\"numpy.fft.rfft\")\n\ndef main() -> str !{}:\n    return \"ok\"\n");
    assert_eq!(r.unwrap(), "ok");
}

#[test]
fn adjacent_scoped_allow_example_errors() {
    let err = run("policy P:\n    allow:\n        ffi.call(\"numpy.fft\")\n    examples:\n        allow:\n            ffi.call(\"numpy.fftpack.rfft\")\n\ndef main() -> str !{}:\n    return \"ok\"\n").unwrap_err();
    assert!(
        err.contains("example claims `allow") && err.contains("ffi.call"),
        "{err}"
    );
}

#[test]
fn adjacent_scoped_forbid_example_errors() {
    let err = run("policy P:\n    forbid:\n        ffi.call(\"numpy.fft\")\n    examples:\n        deny:\n            ffi.call(\"numpy.fftpack.rfft\")\n\ndef main() -> str !{}:\n    return \"ok\"\n").unwrap_err();
    assert!(
        err.contains("example claims `deny") && err.contains("ffi.call"),
        "{err}"
    );
}
