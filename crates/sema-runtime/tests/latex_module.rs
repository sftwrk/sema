//! End-to-end gate for the bounded `latex` native module: pinned txm 0.1.4
//! rendering, `latex.of` serialization across every supported kind, typed
//! failures for every rejection path, and tree/VM parity throughout.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);

fn run(source: &str, vm: bool) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("latex-module")
        .join(format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    sema_runtime::run_project_vm(&root, vm).map(|outcome| outcome.main_result.display())
}

/// One expression, returned raw from `main` with the pure effect row.
fn expression_program(expression: &str) -> String {
    format!("import latex\n\ndef main() -> any !{{}}:\n    return {expression}\n")
}

#[test]
fn render_pins_the_exact_multi_line_block_in_tree_and_vm() {
    let program = expression_program("latex.render(\"\\\\sqrt{x^2+1}\")");
    let tree = run(&program, false).unwrap();
    let vm = run(&program, true).unwrap();
    assert_eq!(tree, vm);
    assert_eq!(tree, " ┌───────\n╲│ x² + 1\n");
}

#[test]
fn render_and_of_cover_the_supported_kinds_in_tree_and_vm() {
    // Joined with a marker so the raw (unquoted) string contents are asserted,
    // not their container repr.
    let program = "import latex\n\ndef main() -> any !{}:\n    parts = [\n        latex.render(\"\\\\frac{1}{2}\"),\n        latex.render(\"E = mc^2\"),\n        latex.render(\"\\\\sum_{i=0}^{n} i\"),\n        latex.of(42),\n        latex.of(QQ(1, 2)),\n        latex.of(QQ(-22, 7)),\n        latex.of(2.5),\n        latex.of(complex(1.0, -2.0)),\n        latex.of([1, 2, 3]),\n        latex.of([[1, 2], [3, 4]]),\n        latex.of((QQ(1, 2), 3)),\n        latex.of(tensor([1.0, 2.0])),\n        latex.of(tensor([complex(1.0, 2.0)])),\n    ]\n    mut out = \"\"\n    for part in parts:\n        out = out + part + \"@@\"\n    return out\n";
    let tree = run(program, false).unwrap();
    let vm = run(program, true).unwrap();
    assert_eq!(tree, vm);
    let parts: Vec<&str> = tree.split("@@").collect();
    assert_eq!(parts.len(), 14, "{parts:?}");
    assert_eq!(parts[0], " 1 \n───\n 2 \n");
    assert_eq!(parts[1], "E = mc²\n");
    assert_eq!(parts[2], "n      \n━━┓    \n❯     i\n━━┛    \ni = 0  \n");
    assert_eq!(parts[3], "42");
    assert_eq!(parts[4], "\\frac{1}{2}");
    assert_eq!(parts[5], "-\\frac{22}{7}");
    assert_eq!(parts[6], "2.5");
    assert_eq!(parts[7], "1.0 - 2.0 i");
    assert_eq!(parts[8], "\\begin{pmatrix} 1 & 2 & 3 \\end{pmatrix}");
    assert_eq!(parts[9], "\\begin{pmatrix} 1 & 2 \\\\ 3 & 4 \\end{pmatrix}");
    assert_eq!(
        parts[10],
        "\\begin{pmatrix} \\frac{1}{2} & 3 \\end{pmatrix}"
    );
    assert_eq!(parts[11], "\\begin{pmatrix} 1.0 & 2.0 \\end{pmatrix}");
    assert_eq!(parts[12], "\\begin{pmatrix} 1.0 + 2.0 i \\end{pmatrix}");
    assert_eq!(parts[13], "");
}

#[test]
fn equation_values_serialize_symbolically_and_compose_with_render() {
    let program = "import latex\n\nequation kinetic_energy(m: any, v: any) -> any:\n    return 1 / 2 * m * v^2\n\nequation d_poly() -> any:\n    return diff(\"x\"^2 + 3*\"x\", \"x\")\n\nequation just_seven() -> any:\n    return 7\n\ndef main() -> any !{}:\n    energy = latex.of(kinetic_energy)\n    derivative = latex.of(d_poly)\n    constant = latex.of(just_seven)\n    pretty = latex.render(energy)\n    return energy + \"@@\" + derivative + \"@@\" + constant + \"@@\" + pretty\n";
    let tree = run(program, false).unwrap();
    let vm = run(program, true).unwrap();
    assert_eq!(tree, vm);
    let parts: Vec<&str> = tree.split("@@").collect();
    assert_eq!(parts.len(), 4, "{parts:?}");
    assert_eq!(parts[0], "\\frac{1}{2} m v^{2}");
    assert_eq!(parts[1], "2 x + 3");
    assert_eq!(parts[2], "7");
    // The composed pretty-print path yields the pinned multi-line block.
    assert_eq!(parts[3], " 1    \n───mv²\n 2    \n");
}

#[test]
fn every_failure_path_is_typed_in_tree_and_vm() {
    for (expression, kind, message) in [
        (
            "latex.render(\"x\" * 5000)",
            "ResourceLimit",
            "latex.render source is 5000 bytes, exceeding the 4096-byte limit",
        ),
        (
            "latex.render(\"\\\\frac{1\")",
            "LatexError",
            "expected RBrace but reached end of input",
        ),
        (
            "latex.render(12)",
            "DTypeError",
            "latex.render source must be str",
        ),
        (
            "latex.of({\"a\": 1})",
            "LatexError",
            "latex.of does not support dict values",
        ),
        (
            "latex.of(\"2 * x\")",
            "LatexError",
            "pass the `equation` value itself for symbolic LaTeX",
        ),
        ("latex.of(math.inf)", "LatexError", "non-finite float"),
        (
            "latex.of([])",
            "LatexError",
            "empty pmatrix has no dimension",
        ),
        (
            "latex.of([[1, 2], [3]])",
            "LatexError",
            "matrix rows must have equal length",
        ),
        (
            "latex.of([1, [2]])",
            "LatexError",
            "matrix entries must be numbers",
        ),
        (
            "latex.of(tensor([true, false]))",
            "LatexError",
            "does not support bool tensors",
        ),
        (
            "latex.of([0] * 2000)",
            "ResourceLimit",
            "exceeding the 4096-byte LaTeX-source limit",
        ),
        (
            "latex.frobnicate(1)",
            "NameError",
            "unknown operation 'latex.frobnicate'",
        ),
        (
            "latex.render(\"x\", \"y\")",
            "TypeError",
            "expects exactly one argument, got 2 positional arguments",
        ),
        (
            "latex.render(\"x\", mode=\"fancy\")",
            "TypeError",
            "does not accept keyword `mode`",
        ),
    ] {
        let program = format!(
            "import math\nimport latex\n\ndef main() -> any !{{}}:\n    return {expression}\n"
        );
        for vm in [false, true] {
            let error = run(&program, vm).expect_err(expression);
            assert!(
                error.contains(kind),
                "{expression} (vm: {vm}): missing kind {kind} in {error}"
            );
            assert!(
                error.contains(message),
                "{expression} (vm: {vm}): missing message {message:?} in {error}"
            );
        }
    }
}

#[test]
fn unsupported_equation_results_fail_typed_naming_the_kind() {
    let program = "import latex\n\nequation truthy() -> any:\n    return 1 < 2\n\ndef main() -> any !{}:\n    return latex.of(truthy)\n";
    for vm in [false, true] {
        let error = run(program, vm).expect_err("bool equation result");
        assert!(error.contains("LatexError"), "{error}");
        assert!(
            error.contains("produced a bool result, which has no LaTeX serialization"),
            "{error}"
        );
    }
}

#[test]
fn module_requires_an_explicit_import() {
    let program = "def main() -> any !{}:\n    return latex.render(\"x\")\n";
    for vm in [false, true] {
        let error = run(program, vm).expect_err("missing import");
        assert!(
            error.contains("module 'latex' used without import"),
            "{error}"
        );
    }
}
