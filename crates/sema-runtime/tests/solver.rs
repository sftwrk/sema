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
