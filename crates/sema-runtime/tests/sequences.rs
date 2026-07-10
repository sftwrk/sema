//! Sequence operations (bug-fix pass): Python-style slicing, and orderable
//! `sorted`/`min`/`max` that sort strings correctly and reject mixed/empty.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn eval(ret: &str, body: &str) -> Result<String, String> {
    let mut h = DefaultHasher::new();
    body.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("seq")
        .join(format!("c{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        format!("def main() -> {ret} !{{}}:\n    return {body}\n"),
    )
    .unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn slicing_matches_python() {
    assert_eq!(eval("list[int]", "[1,2,3,4,5][1:3]").unwrap(), "[2, 3]");
    assert_eq!(eval("list[int]", "[1,2,3,4,5][:2]").unwrap(), "[1, 2]");
    assert_eq!(eval("list[int]", "[1,2,3,4,5][2:]").unwrap(), "[3, 4, 5]");
    assert_eq!(eval("list[int]", "[1,2,3,4,5][-2:]").unwrap(), "[4, 5]");
    assert_eq!(eval("list[int]", "[1,2,3,4,5][::2]").unwrap(), "[1, 3, 5]");
    assert_eq!(
        eval("list[int]", "[1,2,3,4,5][::-1]").unwrap(),
        "[5, 4, 3, 2, 1]"
    );
    assert_eq!(
        eval("list[int]", "[1,2,3,4,5][1:100]").unwrap(),
        "[2, 3, 4, 5]"
    );
    assert_eq!(eval("str", "\"hello\"[::-1]").unwrap(), "olleh");
}

#[test]
fn slice_step_zero_raises() {
    assert!(eval("list[int]", "[1,2,3][::0]")
        .unwrap_err()
        .contains("ValueError"));
}

#[test]
fn sorted_orders_strings_and_rejects_mixed() {
    assert_eq!(
        eval("list[str]", "sorted([\"banana\", \"apple\", \"cherry\"])").unwrap(),
        "[\"apple\", \"banana\", \"cherry\"]"
    );
    assert_eq!(eval("list[int]", "sorted([3, 1, 2])").unwrap(), "[1, 2, 3]");
    assert!(eval("list[int]", "sorted([3, \"a\", 1])")
        .unwrap_err()
        .contains("TypeError"));
    assert_eq!(
        eval("list[int]", "sorted([9007199254740993, 9007199254740992])").unwrap(),
        "[9007199254740992, 9007199254740993]"
    );
    assert_eq!(
        eval("list[bool]", "sorted([true, false])").unwrap(),
        "[false, true]"
    );
}

#[test]
fn fstring_format_spec() {
    assert_eq!(eval("str", "f\"{42:05d}\"").unwrap(), "00042");
    assert_eq!(eval("str", "f\"{3.14159:.2f}\"").unwrap(), "3.14");
    assert_eq!(eval("str", "f\"{7:>5}\"").unwrap(), "    7");
    assert_eq!(eval("str", "f\"{255:x}\"").unwrap(), "ff");
    assert_eq!(eval("str", "f\"{0.847:.1%}\"").unwrap(), "84.7%");
}

#[test]
fn floored_modulo_matches_python() {
    assert_eq!(eval("int", "-7 % 3").unwrap(), "2");
    assert_eq!(eval("int", "7 % 3").unwrap(), "1");
    assert_eq!(eval("int", "-7 % -3").unwrap(), "-1");
    assert_eq!(eval("int", "7 % -3").unwrap(), "-2");
}

#[test]
fn method_op_as_free_function_hints() {
    assert!(eval("int", "append([1], 2)")
        .unwrap_err()
        .contains("method"));
}

#[test]
fn slice_assignment_replaces_range() {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("sliceassign");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> list[int] !{}:\n    xs = [1, 2, 3, 4, 5]\n    xs[1:3] = [9, 9, 9]\n    return xs\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "[1, 9, 9, 9, 4, 5]"
    );
}

#[test]
fn float_parses_strings() {
    assert_eq!(eval("float", "float(\"  3.14 \")").unwrap(), "3.14");
    assert_eq!(eval("float", "float(\"42\")").unwrap(), "42.0");
}

#[test]
fn dict_display_quotes_keys() {
    // A dict reads back with quoted string keys (matches quoted string values).
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("dictdisp");
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("src/main.sema"),
        "def main() -> str !{}:\n    return str({\"a\": 1})\n",
    )
    .unwrap();
    assert_eq!(
        sema_runtime::run_project(&root)
            .unwrap()
            .main_result
            .display(),
        "{\"a\": 1}"
    );
}

#[test]
fn min_max_reject_empty_and_order_strings() {
    assert!(eval("int", "min([])").unwrap_err().contains("ValueError"));
    assert!(eval("int", "max([])").unwrap_err().contains("ValueError"));
    assert_eq!(
        eval("str", "max([\"apple\", \"banana\"])").unwrap(),
        "banana"
    );
    assert_eq!(eval("int", "min([5, 2, 8])").unwrap(), "2");
    assert_eq!(
        eval("int", "max([9007199254740992, 9007199254740993])").unwrap(),
        "9007199254740993"
    );
    assert_eq!(eval("bool", "min([true, false])").unwrap(), "false");
}
