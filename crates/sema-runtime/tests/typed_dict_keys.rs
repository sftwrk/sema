//! Canonical typed-dictionary key semantics across tree-walker and bytecode VM.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn project(source: &str) -> PathBuf {
    let mut hash = DefaultHasher::new();
    source.hash(&mut hash);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("typed-dict-keys")
        .join(format!("{:x}", hash.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn eval(body: &str, vm: bool) -> Result<String, String> {
    let source = format!("import math\ndef main() -> any !{{}}:\n{body}\n");
    sema_runtime::run_project_vm(&project(&source), vm).map(|outcome| outcome.main_result.display())
}

fn run_source(source: &str, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(&project(source), vm).map(|outcome| outcome.main_result.display())
}

#[test]
fn exact_numeric_bool_recursive_and_infinite_keys_round_trip() {
    let body = r#"    d = {
        1: "int",
        1.0: "float",
        QQ(1, 1): "qq",
        true: "bool",
        9223372036854775808: "huge",
        0.1: "float tenth",
        QQ(0.1): "exact binary tenth",
        QQ(1, 10): "decimal tenth",
        -0.0: "negative zero",
        0: "zero",
        math.inf: "infinity",
        (2, true): "tuple",
        Some(3): "enum",
    }
    encoded = json.stringify(d)
    decoded = json.decode(encoded)
    return (
        len(d),
        d[1],
        d[true],
        d[9223372036854775808],
        d[0.1],
        d[QQ(1, 10)],
        d[0],
        d[math.inf],
        d[(2.0, true)],
        d[Some(3.0)],
        decoded == d,
        decoded.keys() == d.keys(),
    )"#;
    let expected = "(9, \"qq\", \"bool\", \"huge\", \"exact binary tenth\", \"decimal tenth\", \"zero\", \"infinity\", \"tuple\", \"enum\", true, true)";
    for vm in [false, true] {
        assert_eq!(eval(body, vm).unwrap(), expected, "vm={vm}");
    }
}

#[test]
fn first_representative_and_dict_methods_are_stable() {
    let body = r#"    d = {1: "first", 1.0: "second", QQ(1, 1): "third", true: "bool"}
    before = d.keys()
    old = d.setdefault(1.0, "ignored")
    d.set(QQ(1, 1), "fourth")
    items = d.items()
    present = d.contains(1.0)
    removed = d.pop(1.0)
    return (before, old, items, present, removed, d.keys(), len(d))"#;
    let expected =
        "([true, 1], \"third\", [(true, \"bool\"), (1, \"fourth\")], true, \"fourth\", [true], 1)";
    for vm in [false, true] {
        assert_eq!(eval(body, vm).unwrap(), expected, "vm={vm}");
    }
}

#[test]
fn constructor_membership_and_iteration_use_canonical_keys() {
    let body = r#"    d = dict([(1, "first"), (1.0, "second"), (true, "bool")])
    out = []
    for key in d:
        out.append(key)
    return (len(d), d[QQ(1, 1)], 1.0 in d, true in d, out)"#;
    let expected = "(2, \"second\", true, true, [true, 1])";
    for vm in [false, true] {
        assert_eq!(eval(body, vm).unwrap(), expected, "vm={vm}");
    }
}

#[test]
fn nan_and_mutable_keys_raise_typed_errors() {
    for body in [
        "    return {math.nan: 1}",
        "    return {[1]: 1}",
        "    return {(1, [2]): 1}",
    ] {
        for vm in [false, true] {
            let error = eval(body, vm).unwrap_err();
            assert!(error.contains("TypeError"), "body={body}, vm={vm}: {error}");
            assert!(
                error.contains("dictionary key"),
                "body={body}, vm={vm}: {error}"
            );
        }
    }
}

#[test]
fn pop_defaults_errors_and_update_preserve_destination_representatives() {
    let body = r#"    left = {1: "left"}
    right = {1.0: "right", true: "bool"}
    left.update(right)
    fallback = left.pop(2, "missing")
    return (left.keys(), left[QQ(1, 1)], fallback)"#;
    for vm in [false, true] {
        assert_eq!(
            eval(body, vm).unwrap(),
            "([true, 1], \"right\", \"missing\")",
            "vm={vm}"
        );
        let error = eval("    d = {}\n    return d.pop(2)", vm).unwrap_err();
        assert!(error.contains("KeyError"), "vm={vm}: {error}");
    }
}

#[test]
fn public_hash_matches_canonical_key_equality() {
    let body = r#"    return (
        hash(1) == hash(1.0) and hash(1) == hash(QQ(1, 1)),
        hash(true) != hash(1),
        hash((1, true)) == hash((1.0, true)),
        hash(Some(QQ(1, 2))) == hash(Some(0.5)),
        hash(math.inf) == hash(math.inf),
    )"#;
    for vm in [false, true] {
        assert_eq!(eval(body, vm).unwrap(), "(true, true, true, true, true)");
    }
}

#[test]
fn public_hash_rejects_unhashable_values_and_invalid_calls() {
    for vm in [false, true] {
        for (body, expected) in [
            (
                "    return hash(math.nan)",
                "NaN is not a valid dictionary key",
            ),
            ("    return hash([])", "unhashable dictionary key"),
            ("    return hash({1: \"x\"})", "unhashable dictionary key"),
            ("    return hash()", "exactly one positional argument"),
            ("    return hash(1, 2)", "exactly one positional argument"),
            (
                "    return hash(value=1)",
                "exactly one positional argument",
            ),
        ] {
            let error = eval(body, vm).unwrap_err();
            assert!(
                error.contains("TypeError") && error.contains(expected),
                "vm={vm}, body={body}: {error}"
            );
        }
    }
}

#[test]
fn ordinary_function_annotations_enforce_typed_dicts() {
    let accepted = r#"def read(value: dict[int, str]) -> str !{}:
    return value[1]

def main() -> any !{}:
    return read({1: "one"})
"#;
    let bad_param_value = r#"def read(value: dict[str, int]) -> int !{}:
    return value["a"]

def main() -> any !{}:
    return read({"a": "bad"})
"#;
    let bad_param_key = r#"def read(value: dict[int, str]) -> str !{}:
    return value[1]

def main() -> any !{}:
    return read({"1": "one"})
"#;
    let bad_return = r#"def values() -> dict[str, int] !{}:
    return {"a": "bad"}

def main() -> any !{}:
    return values()
"#;
    let decorated_bad_return = r#"def short(fn, args) -> any !{}:
    return {"a": "bad"}

@short
def values() -> dict[str, int] !{}:
    return {"a": 1}

def main() -> any !{}:
    return values()
"#;
    for vm in [false, true] {
        assert_eq!(run_source(accepted, vm).unwrap(), "one");
        for source in [
            bad_param_value,
            bad_param_key,
            bad_return,
            decorated_bad_return,
        ] {
            let error = run_source(source, vm).unwrap_err();
            assert!(error.contains("TypeError"), "vm={vm}: {error}");
        }
    }
}

#[test]
fn ordinary_annotations_skip_generics_and_materialize_tensor_lists() {
    let source = r#"import math

def first[T](xs: list[T]) -> T !{}:
    return xs[0]

def normalize(v: list[f64]) -> list[f64] !{}:
    t = tensor(v)
    return t / math.sqrt(dot(t, t))

def as_tensor(v: list[f64]) -> Tensor !{}:
    return v

def dims(v: Tensor) -> list[int] !{}:
    return shape(v)

def main() -> any !{}:
    out = normalize([3.0, 4.0])
    return (
        first(["ok"]),
        round(out[0] * 10.0),
        round(out[1] * 10.0),
        dims(as_tensor([1.0, 2.0])),
        dims([[1.0], [2.0]]),
    )
"#;
    for vm in [false, true] {
        assert_eq!(
            run_source(source, vm).unwrap(),
            "(\"ok\", 6, 8, [2], [2, 1])"
        );
    }
}

#[test]
fn tensor_to_list_annotations_reject_rank_and_dtype_mismatches() {
    for vm in [false, true] {
        for expression in ["tensor(1.0)", "tensor([[1.0]])", "tensor([true])"] {
            let source = format!(
                "def bad() -> list[f64] !{{}}:\n    return {expression}\n\ndef main() -> any !{{}}:\n    return bad()\n"
            );
            let error = run_source(&source, vm).unwrap_err();
            assert!(
                error.contains("TypeError"),
                "vm={vm}: {expression}: {error}"
            );
        }
    }
}

#[test]
fn ordinary_annotations_preserve_struct_lists_through_native_sort() {
    let source = r#"struct Scored:
    id: int
    score: f64

def rank(items: list[Scored]) -> list[Scored] !{}:
    return sort_by_score_desc(items)

def take(items: list[Scored], n: int) -> list[Scored] !{}:
    out = []
    i = 0
    for item in items:
        if i < n:
            out.append(item)
        i = i + 1
    return out

def main() -> any !{}:
    ranked = rank([Scored(id=1, score=0.1), Scored(id=0, score=0.2)])
    top = take(ranked, 1)
    return (len(ranked), top.first().id)
"#;
    for vm in [false, true] {
        assert_eq!(run_source(source, vm).unwrap(), "(2, 0)");
    }
}

#[test]
fn ordinary_annotations_preserve_mutable_argument_identity() {
    let source = r#"struct Box:
    values: list[int]

def push_value(values: list[int], value: int) -> None !{}:
    values.append(value)

def put_value(values: dict[str, int], key: str, value: int) -> None !{}:
    values.set(key, value)

def push_box(box: Box, value: int) -> None !{}:
    box.values.append(value)

def main() -> any !{}:
    xs = []
    mapping = {}
    box = Box(values=[])
    push_value(xs, 1)
    put_value(mapping, "a", 2)
    push_box(box, 3)
    return (xs, mapping.get("a"), box.values)
"#;
    for vm in [false, true] {
        assert_eq!(run_source(source, vm).unwrap(), "([1], 2, [3])");
    }
}

#[test]
fn dictionary_calls_reject_missing_extra_and_keyword_arguments() {
    let invalid = [
        "    d = {}\n    return d.get()",
        "    d = {}\n    return d.keys(1)",
        "    d = {}\n    return d.values(1)",
        "    d = {}\n    return d.items(1)",
        "    d = {}\n    return d.contains()",
        "    d = {}\n    return d.set(1)",
        "    d = {}\n    return d.put(1)",
        "    d = {}\n    return d.pop()",
        "    d = {}\n    return d.remove()",
        "    d = {}\n    return d.setdefault()",
        "    d = {}\n    return d.update({}, {})",
        "    d = {}\n    return d.len(1)",
        "    d = {}\n    return d.size(1)",
        "    d = {}\n    return d.get(key=1)",
        "    return dict([], [])",
        "    return dict(value=[])",
    ];
    for vm in [false, true] {
        for body in invalid {
            let error = eval(body, vm).unwrap_err();
            assert!(error.contains("TypeError"), "vm={vm}, body={body}: {error}");
        }
    }
}
