//! Static type checking in `sema check` (§3.1): catches the errors it is certain
//! about (arity, struct fields, literal/return base mismatch) and leaves
//! uncertain/generative code alone.

use std::fs;
use std::path::PathBuf;

fn check(src: &str) -> Vec<String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("tc{}", src.len()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::check::check_project(&root)
        .unwrap()
        .into_iter()
        .filter(|d| d.severity == sema_runtime::check::Severity::Error)
        .map(|d| d.message)
        .collect()
}

#[test]
fn catches_wrong_arg_type() {
    let e = check("def add(a: int, b: int) -> int !{}:\n    return a + b\ndef main() -> None !{}:\n    x = add(1, \"two\")\n");
    assert!(
        e.iter()
            .any(|m| m.contains("argument 2 of `add` expects `int`, got `str`")),
        "{e:?}"
    );
}

#[test]
fn catches_arity() {
    let too_many = check(
        "def f(a: int) -> int !{}:\n    return a\ndef main() -> None !{}:\n    y = f(1, 2)\n",
    );
    assert!(
        too_many.iter().any(|m| m.contains("takes 1 argument")),
        "{too_many:?}"
    );
    let too_few = check(
        "def g(a: int, b: int) -> int !{}:\n    return a\ndef main() -> None !{}:\n    z = g(1)\n",
    );
    assert!(
        too_few
            .iter()
            .any(|m| m.contains("needs 2 required argument")),
        "{too_few:?}"
    );
}

#[test]
fn catches_unknown_struct_field_and_return_mismatch() {
    let field = check("struct P:\n    x: int\ndef main() -> None !{}:\n    p = P(x=1, z=9)\n");
    assert!(
        field
            .iter()
            .any(|m| m.contains("struct `P` has no field `z`")),
        "{field:?}"
    );
    let ret = check("def name() -> str !{}:\n    return 42\ndef main() -> None !{}:\n    pass\n");
    assert!(
        ret.iter().any(|m| m.contains("return type is `str`")),
        "{ret:?}"
    );
}

#[test]
fn accepts_valid_and_uncertain_code() {
    // Valid typed code, numeric int/float interop, and untyped params: no errors.
    let ok = check(
        "def add(a: int, b: float) -> float !{}:\n    return a + b\ndef flex(x) -> int !{}:\n    return 1\ndef main() -> None !{}:\n    r = add(1, 2)\n    s = flex(\"anything\")\n",
    );
    assert!(ok.is_empty(), "expected no errors, got {ok:?}");
}

#[test]
fn user_signal_function_shadows_builtin_constructor() {
    let errors = check(
        "import math\n\ndef signal() -> Tensor !{}:\n    return tensor([complex(1.0, 2.0)], dtype=\"complex\")\n\ndef main() -> any !{}:\n    return math.exp(signal())\n",
    );
    assert!(errors.is_empty(), "expected no errors, got {errors:?}");
}

#[test]
fn option_binding_survives_loop_reassignment_to_payload() {
    let errors = check(
        "def choose(values: list[int]) -> Option[int] !{}:\n    mut best: Option[int] = None\n    for value in values:\n        if value > 0:\n            best = value\n    return best\n",
    );
    assert!(errors.is_empty(), "expected no errors, got {errors:?}");
}

#[test]
fn expect_binding_unwraps_result_success_type() {
    let errors = check(
        "def load() -> Result[list[int], str] !{}:\n    return Ok([1])\n\ndef consume(values: list[int]) -> int !{}:\n    return len(values)\n\ndef main() -> int !{}:\n    expect values = load():\n        return consume(values)\n    except ValueError:\n        return 0\n",
    );
    assert!(errors.is_empty(), "expected no errors, got {errors:?}");
}

#[test]
fn collection_repetition_and_tensor_return_coercion_match_runtime_types() {
    let errors = check(
        "def normalize(values: list[f64]) -> list[f64] !{}:\n    scaled = tensor(values) / 2.0\n    return scaled\n\ndef consume(values: list[f64]) -> int !{}:\n    return len(values)\n\ndef fill(dim: int) -> list[f64] !{}:\n    values = [0.0] * dim\n    return normalize(values)\n\ndef main() -> list[f64] !{}:\n    normalized: list[f64] = tensor([1.0])\n    consume(tensor([1.0]))\n    return fill(4)\n",
    );
    assert!(errors.is_empty(), "expected no errors, got {errors:?}");
}

#[test]
fn tensor_return_coercion_rejects_incompatible_list_rank() {
    let errors = check(
        "def matrix() -> list[f64] !{}:\n    return tensor([[1.0]])\n\ndef main() -> None !{}:\n    pass\n",
    );
    assert!(
        errors
            .iter()
            .any(|error| error.contains("function's return type is `list[float]`")),
        "expected a rank mismatch, got {errors:?}"
    );
}

#[test]
fn option_annotation_coercion_accepts_payloads_at_typed_boundaries() {
    let errors = check(
        "struct Summary:\n    ticket: Option[int]\n\ndef maybe(flag: bool) -> Option[int] !{}:\n    if flag:\n        return 1\n    return None\n\ndef consume(value: Option[int]) -> int !{}:\n    return 0\n\ndef main() -> Summary !{}:\n    ticket: Option[int] = 1\n    consume(1)\n    return Summary(ticket=1)\n",
    );
    assert!(errors.is_empty(), "expected no errors, got {errors:?}");
}

#[test]
fn option_annotation_coercion_still_rejects_wrong_payloads() {
    let errors = check(
        "struct Summary:\n    ticket: Option[int]\n\ndef wrong() -> Option[int] !{}:\n    return \"bad\"\n\ndef main() -> Summary !{}:\n    return Summary(ticket=\"bad\")\n",
    );
    assert!(
        errors.len() >= 2 && errors.iter().all(|error| error.contains("str")),
        "expected option payload mismatches, got {errors:?}"
    );
}

#[test]
fn custom_operator_inference_uses_the_declared_return_type() {
    let errors = check(
        "struct Book:\n    id: int\n\nstruct Paper:\n    id: int\n\noperator +(book: Book, paper: Paper) -> Book !{}:\n    return book\n\ndef consume(value: Book) -> Book !{}:\n    return value\n\ndef integrate(book: Book, paper: Paper) -> Book !{}:\n    result = book + paper\n    return consume(result)\n\ndef main() -> None !{}:\n    pass\n",
    );
    assert!(errors.is_empty(), "expected no errors, got {errors:?}");
}
