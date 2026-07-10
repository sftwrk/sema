//! Regression tests for the silent-ignore audit: nested-def closures, and policy
//! governance (block-form allow/forbid rules were dropped; net-endpoint policy
//! was never enforced — both fixed).

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    // Key the temp dir on a content hash (not src.len()) so same-length sources
    // don't collide under parallel test execution.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("audit{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn nested_def_is_a_closure() {
    // A nested def must be callable AND capture enclosing locals (was silently
    // dropped, turning the call into a permissive stub).
    let out = run(
        "def outer(x: int) -> int !{}:\n    factor = 10\n    def helper(y: int) -> int !{}:\n        return y * factor\n    return helper(x) + 1\n\ndef main() -> int !{}:\n    return outer(5)\n",
    )
    .unwrap();
    assert_eq!(out, "51");
}

#[test]
fn block_form_forbid_is_enforced() {
    // A block-form `forbid` policy must actually deny (rules were parsed to an
    // empty list before, making the whole policy layer a no-op for block form).
    let out = run(
        "policy NoExec:\n    forbid:\n        code.exec\n\n@NoExec\ndef risky() -> None !{code.exec}:\n    pass\n\ndef main() -> str !{}:\n    expect risky():\n        return \"reached\"\n    except Denied as e:\n        return \"denied\"\n",
    )
    .unwrap();
    assert_eq!(out, "denied");
}

#[test]
fn net_endpoint_policy_is_enforced() {
    // A scoped `allow: net.connect(...)` must deny other endpoints.
    let out = run(
        "policy OnlyMaps:\n    allow:\n        net.connect(\"maps.internal:443\")\n\n@OnlyMaps\ndef reach() -> None !{net.connect}:\n    net.connect(\"evil.example.com:443\")\n\ndef main() -> str !{net.connect}:\n    expect reach():\n        return \"reached\"\n    except Denied as e:\n        return \"denied\"\n",
    )
    .unwrap();
    assert_eq!(out, "denied");
}

#[test]
fn unknown_effect_op_errors() {
    // A call to a typo'd effect op (fs.raed) must error, not silently return None.
    let err = run("def main() -> None !{fs.write}:\n    fs.raed(\"x\")\n").unwrap_err();
    assert!(
        err.contains("NameError") && err.contains("fs.raed"),
        "{err}"
    );
}

#[test]
fn known_effect_op_still_works() {
    let out =
        run("def main() -> str !{fs.write}:\n    fs.write(\"o.txt\", \"hi\")\n    return \"ok\"\n")
            .unwrap();
    assert_eq!(out, "ok");
}

#[test]
fn unknown_library_op_errors() {
    // A typo on a fixed-op library namespace (json/csv) errors too, not just
    // effect namespaces.
    let err = run("def main() -> None !{}:\n    x = json.pares(\"{}\")\n").unwrap_err();
    assert!(
        err.contains("NameError") && err.contains("json.pares"),
        "{err}"
    );
}

#[test]
fn allowed_endpoint_passes() {
    let out = run(
        "policy OnlyMaps:\n    allow:\n        net.connect(\"maps.internal:443\")\n\n@OnlyMaps\ndef reach() -> str !{net.connect}:\n    net.connect(\"maps.internal:443\")\n    return \"ok\"\n\ndef main() -> str !{net.connect}:\n    return reach()\n",
    )
    .unwrap();
    assert_eq!(out, "ok");
}
