//! Release conformance for ordinary function calls across the reference
//! tree-walker and the opt-in bytecode VM. The VM may fall back per function,
//! but selecting it must never change a call result or turn an invalid callee
//! into a fabricated value/no-op.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use sema_runtime::check::{check_project, Severity};

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);

fn project(label: &str, source: &str) -> PathBuf {
    let mut hash = DefaultHasher::new();
    source.hash(&mut hash);
    let serial = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("function-call-conformance")
        .join(format!(
            "{}-{label}-{:x}-{serial}",
            std::process::id(),
            hash.finish()
        ));
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), source).unwrap();
    root
}

fn run(label: &str, source: &str, vm: bool) -> Result<String, String> {
    sema_runtime::run_project_vm(&project(label, source), vm)
        .map(|outcome| outcome.main_result.display())
}

fn assert_engine_parity(label: &str, source: &str, expected: &str) {
    let tree = run(label, source, false).unwrap_or_else(|error| panic!("{label} tree: {error}"));
    let vm = run(label, source, true).unwrap_or_else(|error| panic!("{label} vm: {error}"));
    assert_eq!(tree, vm, "{label}: VM changed call semantics");
    assert_eq!(tree, expected, "{label}: wrong call result");
}

fn assert_typed_failure(label: &str, source: &str, kind: &str, detail: &str) {
    let tree = run(label, source, false).expect_err("tree-walker must reject invalid call");
    let vm = run(label, source, true).expect_err("VM selection must reject invalid call");
    for (engine, error) in [("tree", &tree), ("vm", &vm)] {
        assert!(
            error.contains(kind),
            "{label} {engine}: missing typed error {kind:?}: {error}"
        );
        assert!(
            error.contains(detail),
            "{label} {engine}: missing diagnostic detail {detail:?}: {error}"
        );
        assert!(
            !error.contains("Undefined"),
            "{label} {engine}: invalid call escaped as an undefined value: {error}"
        );
    }
    assert_eq!(tree, vm, "{label}: engines returned different failures");
}

#[test]
fn known_calls_defaults_kwargs_recursion_closures_and_typed_returns_match() {
    let source = r#"import math

def identity(fn, args) -> any !{}:
    return call(fn, args)

@identity
def guarded(x: int, step: int = 1) -> int !{}:
    require x >= 0
    ensure result == x + step
    return x + step

def factorial(n: int) -> int !{}:
    if n <= 1:
        return 1
    return n * factorial(n - 1)

def make_adder(base: int) -> any !{}:
    def add(value: int) -> int !{}:
        return base + value
    return add

def digits(a: int, b: int = 2, c: int = 3) -> int !{}:
    return 100 * a + 10 * b + c

def collect(head: int, *tail: int, **metadata: str) -> str !{}:
    return str(head) + ":" + str(tail) + ":" + metadata["label"]

def widen(value: int) -> f64 !{}:
    return value

struct Box:
    value: int
    def add(self, delta: int = 1) -> int !{}:
        return self.value + delta

def main() -> any !{}:
    add_five = make_adder(5)
    return (
        factorial(6),
        add_five(7),
        digits(c=9, a=1),
        guarded(step=2, x=10),
        Box(value=7).add(delta=3),
        math.sqrt(81.0),
        widen(4),
        collect(1, 2, 3, label="ok"),
        collect(...[4, 5, 6], label="spread"),
    )
"#;
    assert_engine_parity(
        "known-matrix",
        source,
        "(720, 12, 129, 12, 10, 9.0, 4.0, \"1:(2, 3):ok\", \"4:(5, 6):spread\")",
    );
}

#[test]
fn unknown_names_methods_namespaces_and_noncallables_fail_loudly() {
    let cases = [
        (
            "unknown-name",
            "def main() -> any !{}:\n    return missing(1)\n",
            "NameError",
            "undefined name 'missing'",
        ),
        (
            "method-as-free-function",
            "def main() -> any !{}:\n    return append([1], 2)\n",
            "NameError",
            "method, not a free function",
        ),
        (
            "unknown-method",
            "def main() -> any !{}:\n    return [1].frobnicate()\n",
            "AttributeError",
            "frobnicate",
        ),
        (
            "unknown-namespace-member",
            "import math\n\ndef main() -> any !{}:\n    return math.squrt(4.0)\n",
            "NameError",
            "math.squrt",
        ),
        (
            "constant-is-not-callable",
            "import math\n\ndef main() -> any !{}:\n    return math.pi()\n",
            "TypeError",
            "not callable",
        ),
        (
            "value-is-not-callable",
            "def main() -> any !{}:\n    value = 7\n    return value()\n",
            "TypeError",
            "int is not callable",
        ),
    ];
    for (label, source, kind, detail) in cases {
        assert_typed_failure(label, source, kind, detail);
    }
}

#[test]
fn binding_annotation_effect_and_contract_failures_match() {
    let cases = [
        (
            "missing-argument",
            "def f(a: int, b: int) -> int !{}:\n    return a + b\n\ndef main() -> any !{}:\n    return f(1)\n",
            "TypeError",
            "missing argument 'b'",
        ),
        (
            "surplus-positional",
            "def f(a: int) -> int !{}:\n    return a\n\ndef main() -> any !{}:\n    return f(1, 2)\n",
            "TypeError",
            "at most 1 positional arguments",
        ),
        (
            "unexpected-keyword",
            "def f(a: int) -> int !{}:\n    return a\n\ndef main() -> any !{}:\n    return f(nope=1)\n",
            "TypeError",
            "unexpected keyword argument 'nope'",
        ),
        (
            "duplicate-positional-keyword",
            "def f(a: int) -> int !{}:\n    return a\n\ndef main() -> any !{}:\n    return f(1, a=2)\n",
            "TypeError",
            "multiple values for argument 'a'",
        ),
        (
            "wrong-argument-type",
            "def f(a: int) -> int !{}:\n    return a\n\ndef main() -> any !{}:\n    return f(\"one\")\n",
            "TypeError",
            "argument 'a' for f()",
        ),
        (
            "wrong-return-type",
            "def f() -> int !{}:\n    return \"one\"\n\ndef main() -> any !{}:\n    return f()\n",
            "TypeError",
            "return type int",
        ),
        (
            "effect-row-containment",
            "def effectful() -> int !{fs.read}:\n    return 1\n\ndef main() -> any !{}:\n    return effectful()\n",
            "Denied",
            "requires effect fs.read",
        ),
        (
            "decorated-precondition",
            "def identity(fn, args) -> any !{}:\n    return call(fn, args)\n\n@identity\ndef positive(x: int) -> int !{}:\n    require x > 0\n    return x\n\ndef main() -> any !{}:\n    return positive(0)\n",
            "ContractViolation",
            "require failed in positive()",
        ),
        (
            "decorated-postcondition",
            "def replace(fn, args) -> any !{}:\n    return 99\n\n@replace\ndef unchanged(x: int) -> int !{}:\n    ensure result == x\n    return x\n\ndef main() -> any !{}:\n    return unchanged(1)\n",
            "ContractViolation",
            "public postcondition failed",
        ),
    ];
    for (label, source, kind, detail) in cases {
        assert_typed_failure(label, source, kind, detail);
    }
}

#[test]
fn checker_covers_known_signature_and_native_namespace_failures() {
    let source = r#"import math

def f(a: int, b: int = 2) -> int !{}:
    return a + b

def bad_return() -> int !{}:
    return "wrong"

def main() -> any !{}:
    f()
    f(1, 2, 3)
    f(1, a=2)
    f(nope=1)
    f("wrong")
    math.squrt(4.0)
    return bad_return()
"#;
    let diagnostics = check_project(&project("checker-matrix", source)).expect("checker runs");
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>();
    for expected in [
        "needs 1 required argument",
        "takes 2 argument(s) but 3 were given",
        "multiple values for argument `a`",
        "has no keyword parameter `nope`",
        "argument 1 of `f` expects `int`, got `str`",
        "returns `str` but the function's return type is `int`",
        "`math` has no member `squrt`",
    ] {
        assert!(
            errors.iter().any(|error| error.contains(expected)),
            "missing {expected:?}: {errors:?}"
        );
    }
}
