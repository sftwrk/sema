//! `loop … until` surface syntax (do-until, bounded by `max_iters`) and
//! triple-quoted multiline `sem`/`text` capture.

use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn run(src: &str) -> Result<String, String> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("loopu{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn loop_until_basic_do_until() {
    // Body runs until the condition holds; runs at least once, ends at n == 3.
    let out = run("def main() -> int !{}:\n    mut n = 0\n    loop until n >= 3:\n        n = n + 1\n    return n\n").unwrap();
    assert_eq!(out, "3");
}

#[test]
fn loop_until_max_iters_bounds() {
    // Condition never true → stops at the max_iters cap.
    let out = run("def main() -> int !{}:\n    mut m = 0\n    loop until false max_iters 5:\n        m = m + 1\n    return m\n").unwrap();
    assert_eq!(out, "5");
}

#[test]
fn loop_until_condition_beats_cap() {
    // Condition fires before the (larger) cap.
    let out = run("def main() -> int !{}:\n    mut k = 0\n    loop until k >= 2 max_iters 10:\n        k = k + 1\n    return k\n").unwrap();
    assert_eq!(out, "2");
}

#[test]
fn loop_until_break_works() {
    let out = run("def main() -> int !{}:\n    mut b = 0\n    loop until b >= 100:\n        b = b + 1\n        if b == 4:\n            break\n    return b\n").unwrap();
    assert_eq!(out, "4");
}

#[test]
fn multiline_text_is_captured() {
    // Triple-quoted `text` in a template keeps every line (the ergonomic
    // replacement for repeating `text "..."`).
    let out = run(
        "template p() -> Prompt[str]:\n    role user:\n        text \"\"\"First line.\nSecond line.\"\"\"\n\ndef main() -> str !{}:\n    x = p()\n    return str(x.text.contains(\"First line.\")) + \"/\" + str(x.text.contains(\"Second line.\"))\n",
    )
    .unwrap();
    assert_eq!(out, "true/true");
}
