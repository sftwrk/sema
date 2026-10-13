//! Module-local signatures must not leak types or authority across private homonyms.

use std::fs;
use std::path::{Path, PathBuf};

use sema_runtime::check::{check_project, Diagnostic, Severity};
use sema_runtime::Value;

mod common;

fn project(modules: &[(&str, &str)]) -> PathBuf {
    let root = common::fixture_root("module-function-contracts");
    fs::create_dir_all(root.join("src")).unwrap();
    for (name, source) in modules {
        fs::write(root.join("src").join(format!("{name}.sema")), source).unwrap();
    }
    root
}

fn errors(root: &Path) -> Vec<Diagnostic> {
    check_project(root)
        .unwrap()
        .into_iter()
        .filter(|finding| finding.severity == Severity::Error)
        .collect()
}

fn assert_clean(root: &Path) {
    let findings = errors(root);
    assert!(
        findings.is_empty(),
        "{:?}",
        findings
            .iter()
            .map(|finding| (&finding.file, &finding.message))
            .collect::<Vec<_>>()
    );
}

fn assert_pair(root: &Path, integer: i64, text: &str) {
    for vm in [false, true] {
        let outcome = sema_runtime::run_project_vm(root, vm).unwrap();
        let Value::Tuple(values) = outcome.main_result else {
            panic!("expected tuple")
        };
        assert!(matches!(&values[0], Value::Int(value) if *value == integer));
        assert!(matches!(&values[1], Value::Str(value) if value.as_str() == text));
    }
}

#[test]
fn private_parameter_and_return_signatures_are_local_in_both_module_orders() {
    for inferred in [false, true] {
        for reversed in [false, true] {
            let alpha = format!(
                "def helper(value: int) {} !{{}}:\n    return value+1\npub def alpha_value() -> int !{{}}:\n    return helper(2)\n",
                if inferred { "" } else { "-> int" }
            );
            let beta = format!(
                "def helper(left: str, right: str) {} !{{}}:\n    return left+right\npub def beta_value() -> str !{{}}:\n    return helper(\"a\",\"b\")\n",
                if inferred { "" } else { "-> str" }
            );
            let (a, b) = if reversed { ("z", "a") } else { ("a", "z") };
            let main = format!(
                "from {a} import alpha_value\nfrom {b} import beta_value\ndef main() -> any !{{}}:\n    return (alpha_value(),beta_value())\n"
            );
            let root = project(&[(a, &alpha), (b, &beta), ("main", &main)]);
            assert_clean(&root);
            assert_pair(&root, 3, "ab");
        }
    }
}

#[test]
fn genuine_local_arity_errors_remain_in_their_own_files() {
    let root = project(&[
        ("a", "def helper(x: int) -> int !{}:\n    return x\npub def wrong_a() -> int !{}:\n    return helper(1,2)\n"),
        ("z", "def helper(x: int, y: int) -> int !{}:\n    return x+y\npub def wrong_z() -> int !{}:\n    return helper(1)\n"),
        ("main", "def main() -> int !{}:\n    return 0\n"),
    ]);
    let findings = errors(&root);
    assert!(findings
        .iter()
        .any(|finding| finding.file.ends_with("a.sema") && finding.line == 4));
    assert!(findings
        .iter()
        .any(|finding| finding.file.ends_with("z.sema") && finding.line == 4));
}

#[test]
fn private_nominal_list_parameters_do_not_cross_modules() {
    let alpha = "struct AValue:\n    amount: int\ndef helper(values: list[AValue]) -> int !{}:\n    return values[0].amount\npub def alpha_value() -> int !{}:\n    return helper([AValue(amount=9)])\n";
    let beta = "pub struct BValue:\n    amount: int\ndef helper(values: list[BValue]) -> int !{}:\n    return values[0].amount\npub def beta_value() -> int !{}:\n    return helper([BValue(amount=4)])\n";
    let root = project(&[("a", alpha), ("z", beta), ("main", "from a import alpha_value\nfrom z import beta_value\ndef main() -> int !{}:\n    return alpha_value()+beta_value()\n")]);
    assert_clean(&root);
    for vm in [false, true] {
        assert!(matches!(
            sema_runtime::run_project_vm(&root, vm).unwrap().main_result,
            Value::Int(13)
        ));
    }
    let wrong = format!("from z import BValue\n{alpha}pub def wrong(values: list[BValue]) -> int !{{}}:\n    return helper(values)\n");
    fs::write(root.join("src/a.sema"), wrong).unwrap();
    assert!(errors(&root)
        .iter()
        .any(|finding| finding.file.ends_with("a.sema") && finding.line == 9));
}

#[test]
fn imported_aliases_and_namespaces_use_complete_provider_contracts() {
    let a = "pub def value(x: int) -> int !{}:\n    return x+3\n";
    let b = "pub def value(x: str, suffix: str = \"!\") -> str !{}:\n    return x+suffix\n";
    let imports = "from a import value as integer_value\nfrom b import value as string_value\nimport a as numbers\n";
    let unrelated = "def value(a: bool, b: bool, c: bool) -> bool !{}:\n    return a and b and c\n";
    let main = format!("{imports}def main() -> any !{{}}:\n    return (numbers.value(integer_value(1)),string_value(\"x\"))\n");
    let root = project(&[("a", a), ("b", b), ("z", unrelated), ("main", &main)]);
    assert_clean(&root);
    assert_pair(&root, 7, "x!");
    for call in [
        "integer_value()",
        "integer_value(1,2)",
        "integer_value(\"wrong\")",
        "integer_value(1, unexpected=2)",
        "integer_value(1, x=2)",
        "numbers.value(\"wrong\")",
        "string_value(3)",
    ] {
        let bad =
            format!("{imports}def main() -> int !{{}}:\n    ignored = {call}\n    return 0\n");
        fs::write(root.join("src/main.sema"), bad).unwrap();
        assert!(
            errors(&root)
                .iter()
                .any(|finding| finding.file.ends_with("main.sema") && finding.line == 5),
            "call={call}"
        );
    }
}

#[test]
fn declared_and_inferred_authority_belongs_to_the_actual_local_helper() {
    for inferred in [false, true] {
        for reversed in [false, true] {
            let pure = format!("def helper(x: int) -> int {}:\n    return x\npub def clean() -> int !{{}}:\n    return helper(3)\n", if inferred { "" } else { "!{}" });
            let effectful = if inferred {
                "def helper(x: str, y: str) -> str:\n    fs.write(\"effect.txt\",x+y)\n    return x+y\npub def denied() -> str !{}:\n    return helper(\"a\",\"b\")\n"
            } else {
                // A declared ceiling survives even when this body is pure.
                "def helper(x: str, y: str) -> str !{fs.write}:\n    return x+y\npub def denied() -> str !{}:\n    return helper(\"a\",\"b\")\n"
            };
            let (a, b) = if reversed { ("z", "a") } else { ("a", "z") };
            let root = project(&[
                (a, &pure),
                (b, effectful),
                ("main", "def main() -> int !{}:\n    return 0\n"),
            ]);
            let findings = errors(&root);
            assert!(findings
                .iter()
                .any(|finding| finding.file.ends_with(&format!("{b}.sema"))));
            assert!(!findings
                .iter()
                .any(|finding| finding.file.ends_with(&format!("{a}.sema"))));
        }
    }
}

#[test]
fn lexical_unknown_callable_does_not_borrow_a_module_helpers_arity_or_authority() {
    let root = project(&[("main", "def helper(x: int, y: int) -> int !{fs.write}:\n    return x+y\ndef invoke(helper: any) -> any !{}:\n    return helper(4)\ndef increment(x: int) -> int !{}:\n    return x+1\ndef main() -> any !{}:\n    return invoke(increment)\n")]);
    assert_clean(&root);
    for vm in [false, true] {
        assert!(matches!(
            sema_runtime::run_project_vm(&root, vm).unwrap().main_result,
            Value::Int(5)
        ));
    }
}

#[test]
fn circuit_return_annotations_still_check_the_circuit_body() {
    let root = project(&[("main", "circuit broken() -> int !{}:\n    return \"wrong\"\ndef main() -> int !{}:\n    return broken()\n")]);
    assert!(errors(&root)
        .iter()
        .any(|finding| finding.file.ends_with("main.sema") && finding.line == 2));
}

#[test]
fn explicit_function_reexports_preserve_argument_and_authority_checks() {
    for effectful in [false, true] {
        let origin = format!(
            "pub def helper(x: int) -> int {}:\n    return x\n",
            if effectful { "!{fs.write}" } else { "!{}" }
        );
        let argument = if effectful { "1" } else { "\"wrong\"" };
        let main = format!(
            "from facade import helper\ndef main() -> int !{{}}:\n    return helper({argument})\n"
        );
        let root = project(&[
            ("origin", &origin),
            ("facade", "pub from origin import helper\n"),
            ("main", &main),
        ]);
        assert!(errors(&root)
            .iter()
            .any(|finding| finding.file.ends_with("main.sema") && finding.line == 3));
        let aliased = format!("from second import exported as selected\ndef main() -> int !{{}}:\n    return selected({argument})\n");
        fs::write(
            root.join("src/facade.sema"),
            "pub from origin import helper as first\n",
        )
        .unwrap();
        fs::write(
            root.join("src/second.sema"),
            "pub from facade import first as exported\n",
        )
        .unwrap();
        fs::write(root.join("src/main.sema"), aliased).unwrap();
        assert!(errors(&root)
            .iter()
            .any(|finding| finding.file.ends_with("main.sema") && finding.line == 3));
    }
}

#[test]
fn imported_globals_keep_their_providers_imported_quantity_bindings() {
    let root = project(&[
        ("origin", "pub def distance() -> Quantity[m] !{}:\n    return 1m\n"),
        ("provider", "from origin import distance\npub length = distance()\n"),
        ("main", "from provider import length\ndef main() -> None !{}:\n    wrong: Quantity[s] = length\n    return\n"),
    ]);
    assert!(errors(&root)
        .iter()
        .any(|finding| finding.file.ends_with("main.sema") && finding.line == 3));
    fs::write(root.join("src/main.sema"), "from provider import length\ndef main() -> int !{}:\n    valid: Quantity[m] = length\n    ensure valid.value_si == 1.0\n    return 17\n").unwrap();
    assert_clean(&root);
    for vm in [false, true] {
        assert!(matches!(
            sema_runtime::run_project_vm(&root, vm).unwrap().main_result,
            Value::Int(17)
        ));
    }
}
