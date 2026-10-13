//! `bytes` as a full sequence value (D163): construction, indexing, slicing,
//! iteration, membership, `+`/`==`, text encoding, fs round trips, JSON, and
//! the static checker — every runtime behavior in BOTH the tree-walking
//! interpreter and the bytecode VM.

use std::fs;

use sema_runtime::check::{check_project, Severity};

mod common;

fn project(source: &str) -> std::path::PathBuf {
    let root = common::fixture_root("bytes_sequence");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

/// Run `source` under the interpreter and the VM; both must agree on the value,
/// or on the error kind and message (the VM reports coarser source spans).
fn run_both(source: &str) -> Result<String, String> {
    let run = |vm: bool| {
        sema_runtime::run_project_vm(&project(source), vm)
            .map(|outcome| outcome.main_result.display())
            .map_err(|error| match error.split_once(" [main.sema:") {
                Some((message, _)) => message.to_string(),
                None => error,
            })
    };
    let interp = run(false);
    assert_eq!(
        interp,
        run(true),
        "interpreter and VM disagree for:\n{source}"
    );
    interp
}

fn eval(expression: &str) -> Result<String, String> {
    run_both(&format!(
        "def main() -> any !{{}}:\n    return {expression}\n"
    ))
}

fn assert_fails(expression: &str, kind: &str, fragment: &str) {
    let error = eval(expression).expect_err(expression);
    assert!(
        error.contains(kind) && error.contains(fragment),
        "`{expression}` should fail with {kind} mentioning {fragment:?}, got: {error}"
    );
}

fn check_errors(source: &str) -> Vec<String> {
    check_project(&project(source))
        .expect("check runs")
        .into_iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message)
        .collect()
}

#[test]
fn bytes_constructor_index_iteration_membership_and_equality() {
    let source = "\
def main() -> str !{}:
    b = bytes([104, 105, 0, 255])
    e = bytes()
    t = bytes((1, 2))
    c = bytes(b)
    mut seen = 0
    for x in b:
        seen = seen + x
    parts = [str(len(b)), str(len(e)), str(b[0]), str(b[-1]), str(b[-4]), str(seen), str(b == c), str(b != t), str(len(b + t)), str(b + t == bytes([104, 105, 0, 255, 1, 2])), str(255 in b), str(7 in b), str(7 not in b), str(bytes([105, 0]) in b), str(list(t)), str(t), str(e), str(bool(e)), str(bool(b))]
    return \"|\".join(parts)
";
    assert_eq!(
        run_both(source).unwrap(),
        "4|0|104|255|104|464|true|true|6|true|true|false|true|true|[1, 2]|bytes([1, 2])|bytes([])|false|true"
    );
}

#[test]
fn bytes_slices_are_bytes_with_python_bounds() {
    let source = "\
def main() -> str !{}:
    b = bytes([10, 20, 30, 40, 50])
    return \"|\".join([str(b[1:3]), str(b[::-1]), str(b[-2:]), str(b[::2]), str(b[4:1]), str(b[1:3] == bytes([20, 30]))])
";
    assert_eq!(
        run_both(source).unwrap(),
        "bytes([20, 30])|bytes([50, 40, 30, 20, 10])|bytes([40, 50])|bytes([10, 30, 50])|bytes([])|true"
    );
}

#[test]
fn bytes_render_short_values_as_constructor_and_long_values_as_summary() {
    assert_eq!(eval("bytes([0, 1, 255])").unwrap(), "bytes([0, 1, 255])");
    assert_eq!(
        eval("\"x\".repeat(33).encode()").unwrap(),
        "bytes<33 bytes>"
    );
}

#[test]
fn text_crosses_into_bytes_only_through_utf8_encode_and_decode() {
    let source = "\
def main() -> str !{}:
    raw = \"h\\u00e9llo\".encode()
    same = \"h\\u00e9llo\".encode(\"utf-8\")
    kw = raw.decode(encoding=\"UTF-8\")
    return str(len(raw)) + \"|\" + str(raw == same) + \"|\" + kw + \"|\" + raw.decode() + \"|\" + str(raw[1])
";
    assert_eq!(
        run_both(source).unwrap(),
        "6|true|h\u{e9}llo|h\u{e9}llo|195"
    );
}

#[test]
fn bytes_errors_are_typed_and_name_the_offender() {
    assert_fails("bytes([1, 256])", "ValueError", "element 1 is 256");
    assert_fails("bytes([-1])", "ValueError", "element 0 is -1");
    assert_fails("bytes([1, \"a\"])", "TypeError", "element 1 must be an int");
    assert_fails("bytes(\"text\")", "TypeError", ".encode(");
    assert_fails("bytes(3)", "TypeError", "got int");
    assert_fails("bytes([1])[5]", "IndexError", "bytes index 5 out of range");
    assert_fails(
        "bytes([1])[-2]",
        "IndexError",
        "bytes index -2 out of range",
    );
    assert_fails(
        "\"x\".encode(\"latin-1\")",
        "ValueError",
        "unsupported encoding",
    );
    assert_fails(
        "bytes([255]).decode()",
        "ValueError",
        "invalid UTF-8 at byte offset 0",
    );
    assert_fails("bytes([1]).hex()", "AttributeError", "hex");
    assert_fails("300 in bytes([1])", "ValueError", "0..=255");
    assert_fails("\"a\" in bytes([1])", "TypeError", "int or bytes");
    assert_fails("bytes([1]) + [2]", "TypeError", "");
    assert_fails("json.dumps(bytes([1]))", "JsonError", "list(b)");
}

#[test]
fn bytes_annotations_are_enforced_at_runtime() {
    let source = "\
def echo(data: bytes) -> bytes !{}:
    return data

def main() -> str !{}:
    return str(echo(bytes([7])))
";
    assert_eq!(run_both(source).unwrap(), "bytes([7])");
    let wrong = "\
def echo(data: bytes) -> bytes !{}:
    return data

def main() -> any !{}:
    return echo([7])
";
    let error = run_both(wrong).unwrap_err();
    assert!(error.contains("expected bytes, got list"), "{error}");
}

#[test]
fn fs_read_bytes_and_write_bytes_round_trip_bytes() {
    let source = "\
def main() -> str !{fs.write, fs.read}:
    data = bytes([0, 1, 127, 128, 255])
    fs.write_bytes(\"data/a.bin\", data)
    back = fs.read_bytes(\"data/a.bin\")
    fs.write_bytes(\"data/b.bin\", [9, 8])
    other = fs.read_bytes(\"data/b.bin\")
    return str(back == data) + \"|\" + str(back) + \"|\" + str(other) + \"|\" + crypto.sha256(back)
";
    assert_eq!(
        run_both(source).unwrap(),
        "true|bytes([0, 1, 127, 128, 255])|bytes([9, 8])|0150a92bb1212cd00516b65fde0704614760000963874fcbb11eaa734ee87809"
    );
    let rejects_text = "\
def main() -> any !{fs.write}:
    return fs.write_bytes(\"data/t.bin\", \"text\")
";
    let error = run_both(rejects_text).unwrap_err();
    assert!(
        error.contains("TypeError") && error.contains(".encode("),
        "{error}"
    );
    let rejects_range = "\
def main() -> any !{fs.write}:
    return fs.write_bytes(\"data/t.bin\", [1, 999])
";
    let error = run_both(rejects_range).unwrap_err();
    assert!(
        error.contains("ValueError") && error.contains("element 1 is 999"),
        "{error}"
    );
}

#[test]
fn checker_knows_bytes_element_and_method_types() {
    for clean in [
        "def f(b: bytes) -> int !{}:\n    return b[0]\n\ndef main() -> int !{}:\n    return f(bytes([1]))\n",
        "def f(b: bytes) -> list[int] !{}:\n    return list(b)\n\ndef main() -> int !{}:\n    return len(f(bytes()))\n",
        "def f(b: bytes) -> bytes !{}:\n    return b + b[1:]\n\ndef main() -> int !{}:\n    return len(f(bytes()))\n",
        "def f(b: bytes) -> str !{}:\n    return b.decode()\n\ndef main() -> str !{}:\n    return f(\"a\".encode())\n",
        "def f(b: bytes) -> bool !{}:\n    return 1 in b\n\ndef main() -> bool !{}:\n    return f(bytes())\n",
    ] {
        assert_eq!(check_errors(clean), Vec::<String>::new(), "{clean}");
    }
    for (source, fragment) in [
        ("def main() -> str !{}:\n    return bytes([1])\n", "returns `bytes`"),
        ("def main() -> str !{}:\n    return \"a\".encode()\n", "returns `bytes`"),
        ("def f(b: bytes) -> str !{}:\n    return b[0]\n\ndef main() -> str !{}:\n    return f(bytes())\n", "returns `int`"),
        ("def f(b: bytes) -> list[str] !{}:\n    return list(b)\n\ndef main() -> int !{}:\n    return len(f(bytes()))\n", "list[int]"),
        ("def f(b: bytes) -> str !{}:\n    mut s = \"\"\n    for x in b:\n        s = s + x\n    return s\n\ndef main() -> str !{}:\n    return f(bytes())\n", "int"),
        ("def f(b: bytes) -> str !{}:\n    return b.hex()\n\ndef main() -> str !{}:\n    return f(bytes())\n", "`bytes` has no method `hex`"),
        ("def f(b: bytes) -> bytes !{}:\n    return b + \"x\"\n\ndef main() -> int !{}:\n    return len(f(bytes()))\n", "bytes"),
    ] {
        let errors = check_errors(source);
        assert!(
            errors.iter().any(|message| message.contains(fragment)),
            "expected an error mentioning {fragment:?} for:\n{source}\ngot: {errors:?}"
        );
    }
}
