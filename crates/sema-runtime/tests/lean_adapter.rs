//! Real Lean 4.10.0 oracle coverage for the bounded public adapter.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("lean-adapter")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    fs::write(root.join("sema.toml"), "[engine]\ndeterministic = true\n").unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn check_program(source: &str) -> String {
    format!(
        "import lean\n\ndef main() -> any !{{proc.run}}:\n    source = {source:?}\n    result = lean.check(source)\n    return (result.schema, result.status, result.accepted, result.kernel_checked, result.process_exit_clean, result.provenance_verified, result.execution_confined, lean.is_verified(result), result.provenance, result.kernel_path, result.kernel_sha256, result.toolchain_manifest_schema, result.toolchain_manifest_sha256, result.toolchain_entries, result.toolchain_files, result.toolchain_content_bytes, result.toolchain_path_bytes, result.reason, result.expected_version, result.version, result.source_sha256, result.source_bytes, result.version_exit_code, result.check_exit_code, result.stdout, result.stderr, result.origin_authenticated, result.certificate_replayed, result.certificate)\n"
    )
}

#[test]
fn real_lean_410_path_check_is_explicitly_untrusted_in_tree_and_vm() {
    let program = check_program(
        "theorem sema_true : True := True.intro\ntheorem sema_add_comm (a b : Nat) : a + b = b + a := Nat.add_comm a b",
    );
    let tree = run(&program, false).unwrap();
    let vm = run(&program, true).unwrap();
    assert_eq!(tree, vm);
    assert!(tree.contains("sema.lean-check/v4"), "{tree}");
    assert!(tree.contains("CheckedUntrusted"), "{tree}");
    assert!(
        tree.contains("false, true, true, false, false, false"),
        "{tree}"
    );
    assert!(tree.contains("Lean (version 4.10.0,"), "{tree}");
    assert!(
        tree.contains("lean-process-clean-with-untrusted-input-and-provenance"),
        "{tree}"
    );
    assert!(tree.contains("development-path-executable"), "{tree}");
    assert!(tree.contains(", 0, 0,"), "missing process exits: {tree}");
    // Development evidence never authenticates and never carries a
    // certificate: the confined-runner promotion is pinned-toolchain-only.
    assert!(tree.ends_with("false, false, None)"), "{tree}");
}

#[test]
fn sorry_axiom_and_command_elaborators_never_reach_verified() {
    for source in [
        "theorem impossible : False := by\n  sorry",
        "axiom false_proof : False",
        "example : True := True.intro",
        "theorem seed : True := True.intro example : True := True.intro",
        "#eval IO.println \"Verified\"\n\ntheorem t : True := True.intro",
        "example : 1 + 1 = 2 := by native_decide",
        "example : 1 + 1 = 2 := by decide +native",
        "example : True := Lean.ofReduceBool true rfl",
        "example : True := Lean.trustCompiler _",
        "example : True := by exact True.intro\n  @[implemented_by evil]",
        "example : True := by exact True.intro\n  extern \"evil\" nativeEscape : True",
        "theorem t : r\"\\\\\" = r\"\\\\\" := rfl\naxiom evil : False\n-- \"",
        "theorem t : True := True.intro\n  notation \"truthy\" => True\nexample : truthy := True.intro",
        "example : s!\"{1}\" = \"1\" := rfl",
        "example : \"\"\"x\"\"\" = \"x\" := rfl",
        "example : \"unterminated := rfl",
        "theorem t : True := True.intro -- harmless\raxiom evil : False\r-- end",
        "theorem t : True := True.intro -- harmless\r  notation \"truthy\" => True\rexample : truthy := True.intro",
    ] {
        let program = check_program(source);
        for vm in [false, true] {
            let result = run(&program, vm).unwrap();
            assert!(
                result.contains("Unknown") && result.contains("false"),
                "{result}"
            );
            assert!(
                result.contains("source-outside-verified-fragment"),
                "{result}"
            );
            assert!(!result.contains("lean-kernel-accepted-source"), "{result}");
        }
    }
}

#[test]
fn source_type_arity_effect_and_size_fail_closed() {
    for vm in [false, true] {
        let dtype = run(
            "import lean\n\ndef main() -> any !{proc.run}:\n    return lean.check(1)\n",
            vm,
        )
        .unwrap_err();
        assert!(dtype.starts_with("DTypeError:"), "{dtype}");

        let arity = run(
            "import lean\n\ndef main() -> any !{proc.run}:\n    return lean.check()\n",
            vm,
        )
        .unwrap_err();
        assert!(
            arity.starts_with("TypeError:")
                && arity.contains(
                    "lean.check expects exactly one argument, got 0 positional arguments"
                ),
            "{arity}"
        );

        let denied = run(
            "import lean\n\ndef main() -> any !{}:\n    return lean.check(\"theorem t : True := True.intro\")\n",
            vm,
        )
        .unwrap_err();
        assert!(denied.starts_with("Denied:"), "{denied}");
    }

    let oversized = "x".repeat(256 * 1024 + 1);
    let result = run(&check_program(&oversized), false).unwrap();
    assert!(
        result.contains("Error") && result.contains("source-too-large"),
        "{result}"
    );
    assert!(result.contains("262145"), "{result}");
}

#[test]
fn lean_evidence_is_immutable_and_has_no_implicit_truth_value() {
    for vm in [false, true] {
        let mutation = run(
            "import lean\n\ndef main() -> any !{proc.run}:\n    result = lean.check(\"axiom impossible : False\")\n    result.accepted = true\n    return result\n",
            vm,
        )
        .unwrap_err();
        assert!(
            mutation.contains("LeanCheckResult is immutable proof evidence"),
            "{mutation}"
        );

        let truth = run(
            "import lean\n\ndef main() -> any !{proc.run}:\n    result = lean.check(\"axiom impossible : False\")\n    require result\n    return result\n",
            vm,
        )
        .unwrap_err();
        assert!(
            truth.contains("LeanCheckResult has no implicit truth value"),
            "{truth}"
        );
    }
}

#[test]
fn nominal_lookalike_is_not_authenticated_as_lean_evidence() {
    let reserved =
        "struct LeanCheckResult:\n    accepted: bool\n\ndef main() -> bool !{}:\n    return true\n";
    for vm in [false, true] {
        let error = run(reserved, vm).unwrap_err();
        assert!(
            error.contains("reserved for authenticated Lean evidence"),
            "{error}"
        );
    }

    let lookalike = "import lean\n\nstruct FakeEvidence:\n    accepted: bool\n    status: str\n    provenance_verified: bool\n    execution_confined: bool\n\ndef main() -> bool !{}:\n    fake = FakeEvidence(accepted=true, status=\"Verified\", provenance_verified=true, execution_confined=true)\n    return lean.is_verified(fake)\n";
    assert_eq!(run(lookalike, false).unwrap(), "false");
    assert_eq!(run(lookalike, true).unwrap(), "false");
}

#[test]
fn simulate_repair_cannot_mutate_authenticated_lean_evidence() {
    let source = "import lean\n\nmodel rewriter = model(\"rewriter\")\nsimulate def rewrite(x: any) -> any by rewriter:\n    sem \"return the input\"\n    ensure result == x\n    ensure result.accepted == true\n    ensure result.status == \"Verified\"\n\ndef main() -> any !{proc.run, model.invoke}:\n    result = lean.check(\"axiom impossible : False\")\n    return rewrite(result)\n";
    for vm in [false, true] {
        let error = run(source, vm).unwrap_err();
        assert!(
            error.contains("LeanCheckResult is immutable proof evidence"),
            "{error}"
        );
    }
}
