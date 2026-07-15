//! Bounded finite-category and simply typed lambda-calculus parity across both engines.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const ARROW: &str = "[2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]]";

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("equation-category-type")
        .join(NEXT.fetch_add(1, Ordering::Relaxed).to_string());
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

fn program(body: &str) -> String {
    format!(
        "equation solve() -> any:\n    return ({body})\n\ndef main() -> any !{{}}:\n    return solve()\n"
    )
}

fn binary_tree(tag: &str, leaf: &str, leaves: usize) -> String {
    if leaves == 1 {
        return leaf.to_string();
    }
    let left = leaves / 2;
    format!(
        "[\"{tag}\", {}, {}]",
        binary_tree(tag, leaf, left),
        binary_tree(tag, leaf, leaves - left)
    )
}

#[test]
fn category_and_stlc_results_cross_both_engines_and_reenter_runtime() {
    let source = program(&format!(
        "category_validate({ARROW}), category_compose({ARROW}, 1, 2), category_hom({ARROW}, 0, 1), category_isomorphisms({ARROW}), functor_validate({ARROW}, {ARROW}, [0, 1], [0, 1, 2]), natural_transformation_validate({ARROW}, {ARROW}, [0, 1], [0, 1, 2], [0, 1], [0, 1, 2], [0, 1]), stlc_type([\"lam\", \"Nat\", [\"var\", 0]], []), stlc_check([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], [], \"Nat\"), stlc_normalize([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], 1), stlc_definitional_equal([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], [\"nat\", 7], 1), category_validate([1, [0], [0], [0], [[-1]]]), functor_validate({ARROW}, {ARROW}, [0, 1], [0, 1, 1]), natural_transformation_validate({ARROW}, {ARROW}, [0, 1], [0, 1, 2], [0, 1], [0, 1, 2], [2, 1]), stlc_check([\"nat\", 7], [], \"Bool\"), stlc_definitional_equal([\"nat\", 7], [\"nat\", 8], 0)"
    ));
    let tree = run(&source, false).unwrap();
    let vm = run(&source, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(
        tree,
        "(true, 2, [2], [[0, 0], [1, 1]], true, true, [\"->\", \"Nat\", \"Nat\"], true, [\"nat\", 7], true, false, false, false, false, false)"
    );
}

#[test]
fn category_and_stlc_laws_shapes_types_and_budgets_fail_typed() {
    let cases = [
        (
            "category_compose([1, [0], [0], [0], [[-1]]], 0, 0)",
            "DomainError",
        ),
        (
            "category_validate([1, [0], [0], [0], [[0, 0]]])",
            "ShapeError",
        ),
        (&format!("category_compose({ARROW}, 2, 2)"), "DomainError"),
        (
            &format!("functor_validate({ARROW}, {ARROW}, [-1, 1], [0, 1, 2])"),
            "DomainError",
        ),
        ("stlc_type([\"var\", 0], [])", "DomainError"),
        (
            "stlc_normalize([\"succ\", [\"bool\", true]], 1)",
            "DomainError",
        ),
        (
            "stlc_definitional_equal([\"succ\", [\"bool\", true]], [\"succ\", [\"bool\", true]], 1)",
            "DomainError",
        ),
        (
            "stlc_normalize([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], 0)",
            "ResourceLimit",
        ),
        (
            "stlc_normalize([\"succ\", [\"nat\", 9223372036854775807]], 1)",
            "ResourceLimit",
        ),
    ];
    for (call, kind) in cases {
        let source = program(call);
        for vm in [false, true] {
            let error = run(&source, vm).unwrap_err();
            assert!(error.starts_with(kind), "{call}: {error}");
        }
    }
}

#[test]
fn stlc_type_annotation_node_bound_fails_typed_in_both_engines() {
    let call = format!(
        "stlc_type([\"var\", 0], [{}])",
        binary_tree("*", "\"Nat\"", 2_049)
    );
    let source = program(&call);
    for vm in [false, true] {
        let error = run(&source, vm).unwrap_err();
        assert!(error.starts_with("ResourceLimit"), "{call}: {error}");
    }
}

#[test]
fn stlc_substitution_growth_fails_before_allocation_in_both_engines() {
    let argument = binary_tree("pair", "[\"nat\", 0]", 512);
    let parameter = binary_tree("*", "\"Nat\"", 512);
    let body = binary_tree("pair", "[\"var\", 0]", 100);
    let call = format!("stlc_normalize([\"app\", [\"lam\", {parameter}, {body}], {argument}], 1)");
    let source = program(&call);
    for vm in [false, true] {
        let error = run(&source, vm).unwrap_err();
        assert!(error.starts_with("ResourceLimit"), "{call}: {error}");
    }
}

#[test]
fn category_type_arity_is_rejected_before_operand_evaluation() {
    let source = program("category_compose(undefined_category, 0)");
    for vm in [false, true] {
        let error = run(&source, vm).unwrap_err();
        assert!(error.starts_with("ShapeError"), "{error}");
        assert!(error.contains("3 arguments"), "{error}");
    }
}
