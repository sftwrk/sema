//! Regressions for the silent-no-op class: constructs that used to parse, pass
//! `sema check`, and then do nothing (or quietly produce a wrong value) at run
//! time. Each test pins the *observable* behaviour the fix introduced, so a
//! reappearance fails loudly here instead of in a user's program.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_PROJECT: AtomicU64 = AtomicU64::new(0);

struct Project {
    root: PathBuf,
}

impl Project {
    fn new(label: &str) -> Self {
        let unique = NEXT_PROJECT.fetch_add(1, Ordering::Relaxed);
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("noop-{label}-{}-{unique}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let project = Self { root };
        let package = project.package_name();
        project.write(
            "sema.toml",
            format!("[package]\nname = \"{package}\"\nedition = \"2026\"\nversion = \"0.1.0\"\n\n[engine]\nseed = 42\n"),
        );
        project
    }

    fn package_name(&self) -> String {
        self.root
            .file_name()
            .unwrap()
            .to_string_lossy()
            .replace('-', "_")
    }

    fn write(&self, relative: impl AsRef<Path>, source: impl AsRef<[u8]>) {
        let path = self.root.join(relative.as_ref());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }

    fn main(label: &str, source: &str) -> Self {
        let project = Self::new(label);
        project.write("src/main.sema", source);
        project
    }

    fn run_error(&self) -> String {
        match sema_runtime::run_project(&self.root) {
            Err(error) => error,
            Ok(_) => panic!("project run unexpectedly succeeded"),
        }
    }

    fn run_ok(&self) {
        if let Err(error) = sema_runtime::run_project(&self.root) {
            panic!("project run failed: {error}");
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A name that is neither field nor method used to yield a truthy bound method that silently steered `if`.
#[test]
fn missing_struct_field_raises_instead_of_answering_truthy() {
    let project = Project::main("missing-struct-field-rai", "struct Resp:\n    status_code: int\n\ndef main() -> None !{}:\n    r = Resp(status_code=200)\n    if r.statuscode:\n        print(\"TRUTHY\")");
    let error = project.run_error();
    assert!(
        error.contains("AttributeError") && error.contains("statuscode"),
        "unexpected error: {error}"
    );
}

/// A field with a default and no other tail clause parsed as a local assignment, so the struct never declared it.
#[test]
fn struct_field_default_survives_the_parser() {
    let project = Project::main("struct-field-default-sur", "struct Cfg:\n    endpoint: str\n    verify_tls: bool = true\n\ndef main() -> None !{}:\n    c = Cfg(endpoint=\"host\")\n    ensure c.verify_tls");
    project.run_ok();
}

/// `policy attach` sat in a do-nothing arm, so the effect it forbade still ran.
#[test]
fn module_level_policy_attach_denies_the_effect() {
    let project = Project::main("module-level-policy-atta", "import io\n\npolicy NoWrites:\n    forbid cap:\n        fs.write\n\npolicy attach NoWrites\n\ndef main() -> None !{fs.write}:\n    io.write_file(\"out.txt\", \"written\")");
    let error = project.run_error();
    assert!(
        error.contains("Denied") && error.contains("NoWrites"),
        "unexpected error: {error}"
    );
}

/// Only Assign/Expr ran at module level, so a module-level `if`/`for` parsed, checked clean, and never executed.
#[test]
fn module_level_control_flow_executes() {
    let project = Project::main("module-level-control-flo", "mut ROWS = 0\n\nfor i in range(3):\n    ROWS = ROWS + 1\n\nif ROWS == 3:\n    STATUS = \"ran\"\nelse:\n    STATUS = \"skipped\"\n\ndef main() -> None !{}:\n    ensure ROWS == 3\n    ensure STATUS == \"ran\"");
    project.run_ok();
}

/// A single-segment import of a module that does not exist bound a phantom namespace handle.
#[test]
fn unresolved_single_segment_import_is_an_error() {
    let project = Project::main(
        "unresolved-single-segmen",
        "import nonexistent_module\n\ndef main() -> None !{}:\n    print(\"loaded\")",
    );
    let error = project.run_error();
    assert!(
        error.contains("unresolved import") && error.contains("nonexistent_module"),
        "unexpected error: {error}"
    );
}

/// A real ambient namespace still imports.
#[test]
fn ambient_namespace_import_still_binds() {
    let project = Project::main(
        "ambient-namespace-import",
        "import io\n\ndef main() -> None !{fs.read}:\n    ensure io.exists(\"sema.toml\")",
    );
    project.run_ok();
}

/// `io.lines` returned [] for a missing file, making \"no such path\" and \"empty file\" indistinguishable.
#[test]
fn io_lines_reports_an_unreadable_path() {
    let project = Project::main("io-lines-reports-an-unre", "import io\n\ndef main() -> None !{fs.read}:\n    rows = io.lines(\"does_not_exist.txt\")\n    print(str(len(rows)))");
    let error = project.run_error();
    assert!(
        error.contains("IOError") && error.contains("io.lines"),
        "unexpected error: {error}"
    );
}

/// Same rule for the CSV reader, which shares the path.
#[test]
fn csv_read_rows_reports_an_unreadable_path() {
    let project = Project::main("csv-read-rows-reports-an", "import csv\n\ndef main() -> None !{fs.read}:\n    rows = csv.read_rows(\"no_such_table.csv\")\n    print(str(len(rows)))");
    let error = project.run_error();
    assert!(
        error.contains("IOError") && error.contains("csv.read_rows"),
        "unexpected error: {error}"
    );
}

/// Bindings are immutable by default (§3.8 D28).
#[test]
fn rebinding_a_plain_binding_is_refused() {
    let project = Project::main(
        "rebinding-a-plain-bindin",
        "def main() -> None !{}:\n    x = 1\n    x = 2\n    print(str(x))",
    );
    let error = project.run_error();
    assert!(
        error.contains("ImmutableBindingError"),
        "unexpected error: {error}"
    );
}

/// `mut` opts into rebinding.
#[test]
fn a_mut_binding_rebinds() {
    let project = Project::main(
        "a-mut-binding-rebinds",
        "def main() -> None !{}:\n    mut x = 1\n    x = 2\n    ensure x == 2",
    );
    project.run_ok();
}

/// A loop body shares its frame, so a declaration inside it re-executes each iteration: fresh, not a rebind.
#[test]
fn a_declaration_inside_a_loop_body_is_not_a_rebind() {
    let project = Project::main("a-declaration-inside-a-l", "def main() -> None !{}:\n    mut rows = []\n    for i in range(3):\n        row = [i]\n        rows.append(row)\n    ensure len(rows) == 3");
    project.run_ok();
}

/// Accumulating across iterations reads a binding an earlier statement declared, so it still requires `mut`.
#[test]
fn accumulating_across_iterations_requires_mut() {
    let project = Project::main("accumulating-across-iter", "def main() -> None !{}:\n    total = 0\n    for i in range(3):\n        total = total + i\n    print(str(total))");
    let error = project.run_error();
    assert!(
        error.contains("ImmutableBindingError") && error.contains("total"),
        "unexpected error: {error}"
    );
}

/// Destructuring is an assignment and obeys the same rule.
#[test]
fn destructuring_onto_a_plain_binding_is_refused() {
    let project = Project::main(
        "destructuring-onto-a-pla",
        "def main() -> None !{}:\n    a = 1\n    b = 2\n    (a, b) = (3, 4)\n    print(str(a))",
    );
    let error = project.run_error();
    assert!(
        error.contains("ImmutableBindingError"),
        "unexpected error: {error}"
    );
}

/// §3.8: aggregates are shared handles, pinning the documented reference semantics.
#[test]
fn aggregates_are_reference_semantic() {
    let project = Project::main("aggregates-are-reference", "def main() -> None !{}:\n    mut a = [1, 2, 3]\n    b = a\n    a.append(4)\n    ensure len(b) == 4");
    project.run_ok();
}

/// `x += e` desugars to `x = x + e` (§3.8), so it rebinds a `mut` binding.
#[test]
fn augmented_assignment_rebinds_a_mut_binding() {
    let project = Project::main(
        "aug-assign-mut",
        "def main() -> None !{}:\n    mut x = 1\n    x += 2\n    ensure x == 3\n",
    );
    project.run_ok();
}

/// All six operators, on a name, a parameter, a mut struct field, and a list element.
#[test]
fn every_augmented_operator_runs_on_every_target_kind() {
    let project = Project::main(
        "aug-assign-all",
        "struct Counter:\n    n: int\n\ndef bump(n: int) -> int !{}:\n    n += 1\n    return n\n\ndef main() -> None !{}:\n    mut a = 10\n    a += 5\n    a -= 3\n    a *= 2\n    a //= 5\n    a %= 3\n    ensure a == 1\n    mut f = 7.0\n    f /= 2.0\n    ensure f == 3.5\n    mut c = Counter(n=1)\n    c.n += 4\n    c.n *= 2\n    ensure c.n == 10\n    mut xs = [1, 2, 3]\n    xs[1] *= 10\n    xs[2] -= 1\n    ensure xs == [1, 20, 2]\n    ensure bump(4) == 5\n",
    );
    project.run_ok();
}

/// The desugar is a rebind, so a plain (immutable) binding refuses it.
#[test]
fn augmented_assignment_on_a_plain_binding_is_refused() {
    let project = Project::main(
        "aug-assign-immutable",
        "def main() -> None !{observe.record}:\n    x = 1\n    x += 1\n    print(str(x))",
    );
    let error = project.run_error();
    assert!(
        error.contains("ImmutableBindingError") && error.contains('x'),
        "unexpected error: {error}"
    );
}

impl Project {
    fn check_messages(&self) -> Vec<String> {
        match sema_runtime::check::check_project(&self.root) {
            Ok(diagnostics) => diagnostics.into_iter().map(|d| d.message).collect(),
            Err(error) => panic!("check failed: {error}"),
        }
    }
}

/// The check-side whitelist and the runtime had drifted: a clause only its
/// parent construct reads passed the lint standing alone in a def body.
#[test]
fn a_clause_outside_its_parent_is_reported() {
    let project = Project::main(
        "clause-alone",
        "def main() -> None !{}:\n    restart limit=1\n    print(\"done\")\n",
    );
    let messages = project.check_messages();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("restart") && m.contains("supervise:")),
        "expected `restart` to be reported outside its parent, got: {messages:?}"
    );
}

/// The same clause under the construct that reads it stays silent.
#[test]
fn a_clause_under_its_parent_is_accepted() {
    let project = Project::main("clause-parent", "def main() -> None !{}:\n    supervise:\n        restart limit=1\n        print(\"done\")\n");
    let messages = project.check_messages();
    assert!(
        !messages.iter().any(|m| m.contains("restart")),
        "`restart` under `supervise:` must not warn, got: {messages:?}"
    );
}

/// A nested callable runs on its own, so it does not inherit `solve:`.
#[test]
fn a_clause_in_a_nested_def_does_not_inherit_its_parent() {
    let project = Project::main("clause-nested", "def main() -> None !{}:\n    solve:\n        def inner() -> None !{}:\n            var y\n        print(\"done\")\n");
    let messages = project.check_messages();
    assert!(
        messages
            .iter()
            .any(|m| m.contains("var") && m.contains("solve:")),
        "a nested def must not inherit `solve:`, got: {messages:?}"
    );
}

/// A pattern variable belongs to its construct, not to an assignment, so a
/// later loop may reuse a name an earlier statement bound. This is ordinary
/// code across the ecosystem and must not be mistaken for a rebind.
#[test]
fn a_loop_variable_may_reuse_an_earlier_name() {
    let project = Project::main("loop-reuse", "def main() -> None !{}:\n    mut seen = []\n    for d in range(2):\n        k = d * 2\n        seen.append(k)\n    for k in range(3):\n        seen.append(k)\n    ensure len(seen) == 5\n");
    project.run_ok();
}

/// A pattern binding stays in the frame that runs the body: it must not reach
/// out and overwrite a binding of the same name in an enclosing scope.
#[test]
fn a_loop_variable_does_not_clobber_an_outer_binding() {
    let project = Project::main("loop-outer", "OUTER = 7\n\ndef touch() -> None !{}:\n    for OUTER in range(3):\n        pass\n\ndef main() -> None !{}:\n    touch()\n    ensure OUTER == 7\n");
    project.run_ok();
}

/// `print` is a console-routed log record (§5.27): it demands
/// `observe.record`, so an explicitly pure body cannot print — at run time as
/// in `sema check`.
#[test]
fn print_in_an_explicitly_pure_body_is_denied() {
    let project = Project::main("print-pure", "def shout() -> int !{}:\n    print(\"hi\")\n    return 1\n\ndef main() -> None !{observe.record}:\n    print(shout())\n");
    let error = project.run_error();
    assert!(
        error.contains("Denied") && error.contains("observe.record"),
        "unexpected error: {error}"
    );
    let allowed = Project::main("print-row", "def shout() -> int !{observe.record}:\n    print(\"hi\")\n    return 1\n\ndef main() -> None !{observe.record}:\n    print(shout())\n");
    allowed.run_ok();
}

/// An omitted row is inferred, not `!{}`: a row-less helper may perform what
/// its caller's row grants (which `sema check` proves covers the inferred
/// row), and is denied what the caller does not hold.
#[test]
fn an_omitted_row_runs_under_its_callers_row() {
    let project = Project::main("inferred-row", "def helper() -> int:\n    log.info(\"helping\")\n    print(\"hi\")\n    return 1\n\ndef main() -> None !{observe.record}:\n    ensure helper() == 1\n");
    project.run_ok();
    let denied = Project::main("inferred-row-denied", "def helper() -> int:\n    print(\"hi\")\n    return 1\n\ndef main() -> None !{}:\n    x = helper()\n");
    let error = denied.run_error();
    assert!(
        error.contains("Denied") && error.contains("observe.record"),
        "unexpected error: {error}"
    );
}

/// `sorted(key=, reverse=)` used to ignore its keywords and compare the raw
/// items. The key now drives a stable order (equal keys keep input order,
/// also under `reverse=true`) and an unknown keyword is a TypeError.
#[test]
fn sorted_honours_key_and_reverse_and_rejects_unknown_keywords() {
    let project = Project::main(
        "sorted-key",
        "def main() -> None:\n    xs = [[3.0, 1], [1.0, 2], [3.0, 0], [2.0, 9]]\n    ensure sorted(xs, key=lambda v: v[0]) == [[1.0, 2], [2.0, 9], [3.0, 1], [3.0, 0]]\n    ensure sorted(xs, key=lambda v: v[0], reverse=true) == [[3.0, 1], [3.0, 0], [2.0, 9], [1.0, 2]]\n    ensure sorted([3, 1, 2], reverse=true) == [3, 2, 1]\n",
    );
    project.run_ok();
    let unknown = Project::main(
        "sorted-unknown",
        "def main() -> None:\n    xs = sorted([3, 1], cmp=1)\n",
    );
    let error = unknown.run_error();
    assert!(
        error.contains("TypeError") && error.contains("cmp"),
        "unexpected error: {error}"
    );
}
