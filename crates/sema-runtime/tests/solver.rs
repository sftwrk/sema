//! Neurosymbolic constraint solving (§5.51): `solve:` / `solve all:` over finite
//! domains via backtracking + forward checking.

use std::fs;
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("solve{}", src.len()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn first_solution_binds_variables() {
    let out = run(
        "def main() -> str !{}:\n    solve:\n        var x in range(1, 10)\n        var y in range(1, 10)\n        constraint x + y == 10\n        constraint x < y\n    return str(x) + \",\" + str(y)\n",
    )
    .unwrap();
    assert_eq!(out, "1,9");
}

#[test]
fn solve_all_enumerates() {
    let out = run(
        "def main() -> int !{}:\n    solve all:\n        var a in range(1, 6)\n        var b in range(1, 6)\n        constraint a + b == 6\n        constraint a <= b\n    return len(solutions)\n",
    )
    .unwrap();
    assert_eq!(out, "3"); // (1,5),(2,4),(3,3)
}

#[test]
fn unsatisfiable_raises() {
    let err = run(
        "def main() -> int !{}:\n    solve:\n        var x in range(1, 4)\n        constraint x > 10\n    return x\n",
    )
    .unwrap_err();
    assert!(err.contains("Unsatisfiable"), "{err}");
}

#[test]
fn three_var_ordering() {
    let out = run(
        "def main() -> str !{}:\n    solve:\n        var a in range(1, 6)\n        var b in range(1, 6)\n        var c in range(1, 6)\n        constraint a < b\n        constraint b < c\n        constraint a + b + c == 9\n    return str(a) + str(b) + str(c)\n",
    )
    .unwrap();
    assert_eq!(out, "135");
}

/// ORDER KEY lock: `solve all` enumerates depth-first in variable DECLARATION
/// order with each domain in iteration order — solutions ascend
/// lexicographically by the assignment tuple.
#[test]
fn solve_all_order_is_declaration_then_domain_ascending() {
    let out = run(
        "def main() -> str !{}:\n    solve all:\n        var a in range(1, 3)\n        var b in range(1, 3)\n        constraint a + b >= 3\n    parts = []\n    for s in solutions:\n        parts.append(str(s[\"a\"]) + str(s[\"b\"]))\n    return \",\".join(parts)\n",
    )
    .unwrap();
    assert_eq!(out, "12,21,22");
}

/// Every accepted solution emits a verified, replayable `solve.certificate`
/// journal record (domain values + assignment + verified flag).
#[test]
fn accepted_solutions_journal_verified_certificates() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("solvecert");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> int !{}:\n    solve all:\n        var x in range(1, 4)\n        var y in range(1, 4)\n        constraint x + y == 4\n    return len(solutions)\n",
    )
    .unwrap();
    let out = sema_runtime::run_project(&root).unwrap();
    assert_eq!(out.main_result.display(), "3"); // (1,3), (2,2), (3,1)
    let mut certificates = Vec::new();
    for run_dir in fs::read_dir(root.join(".sema/runs")).unwrap().flatten() {
        let journal = run_dir.path().join("journal.jsonl");
        if let Ok(text) = fs::read_to_string(&journal) {
            certificates.extend(
                text.lines()
                    .filter(|line| line.contains("\"kind\":\"solve.certificate\""))
                    .map(str::to_string),
            );
        }
    }
    assert_eq!(
        certificates.len(),
        3,
        "one certificate per accepted solution"
    );
    for line in &certificates {
        assert!(line.contains("\"verified\":\"true\""), "{line}");
        assert!(line.contains("\"replayable\":\"true\""), "{line}");
        assert!(line.contains("x∈[1 2 3](3)"), "{line}");
    }
    assert!(certificates[0].contains("x=1,y=3"), "{}", certificates[0]);
    assert!(certificates[1].contains("x=2,y=2"), "{}", certificates[1]);
    assert!(certificates[2].contains("x=3,y=1"), "{}", certificates[2]);
}
