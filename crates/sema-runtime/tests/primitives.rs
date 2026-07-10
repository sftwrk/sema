//! Primitives (§3.1): reduced-precision width casts (f16/bf16/f8, i8/u8/…),
//! string methods, and user operator overloads across numeric types.

use std::collections::hash_map::DefaultHasher;
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn eval(ret: &str, body: &str) -> Result<String, String> {
    let mut h = DefaultHasher::new();
    body.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("prim")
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

fn run(src: &str) -> Result<String, String> {
    let mut h = DefaultHasher::new();
    src.hash(&mut h);
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("prim")
        .join(format!("p{:x}", h.finish()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(root.join("src/main.sema"), src).unwrap();
    sema_runtime::run_project(&root).map(|o| o.main_result.display())
}

#[test]
fn integer_widths_wrap() {
    assert_eq!(eval("int", "i8(200)").unwrap(), "-56");
    assert_eq!(eval("int", "u8(300)").unwrap(), "44");
    assert_eq!(eval("int", "i16(70000)").unwrap(), "4464");
    assert_eq!(eval("int", "u16(-1)").unwrap(), "65535");
    assert_eq!(eval("int", "i8(127)").unwrap(), "127");
}

#[test]
fn float_widths_round() {
    // f16/f8 lose precision; f64 keeps it.
    assert_ne!(eval("f64", "f16(0.1)").unwrap(), "0.1");
    assert_eq!(eval("f64", "f16(0.5)").unwrap(), "0.5");
    assert_eq!(eval("f64", "f8(1000.0)").unwrap(), "448.0"); // saturates
    assert_eq!(eval("f64", "f8(-1000.0)").unwrap(), "-448.0");
    assert_eq!(eval("f64", "f32(1.5)").unwrap(), "1.5");
}

#[test]
fn string_methods() {
    assert_eq!(eval("int", "\"hello world\".find(\"world\")").unwrap(), "6");
    assert_eq!(eval("int", "\"abcabc\".rfind(\"a\")").unwrap(), "3");
    assert_eq!(eval("int", "\"missing\".find(\"z\")").unwrap(), "-1");
    assert_eq!(eval("int", "\"a,b,a\".count(\"a\")").unwrap(), "2");
    assert_eq!(eval("str", "\"  hi  \".lstrip()").unwrap(), "hi  ");
    assert_eq!(eval("str", "\"  hi  \".rstrip()").unwrap(), "  hi");
    assert_eq!(eval("str", "\"hello\".substring(1, 3)").unwrap(), "ell");
    assert_eq!(eval("str", "\"hELLO\".capitalize()").unwrap(), "Hello");
    assert_eq!(eval("str", "\"the fox\".title()").unwrap(), "The Fox");
    assert_eq!(eval("bool", "\"123\".isdigit()").unwrap(), "true");
    assert_eq!(eval("bool", "\"12a\".isdigit()").unwrap(), "false");
    assert_eq!(eval("str", "\"ab\".repeat(3)").unwrap(), "ababab");
}

#[test]
fn operator_overloads_across_numeric_types() {
    let src = "struct V:\n    x: f64\n\noperator +(a: V, b: V) -> V !{}:\n    return V(x=a.x + b.x)\n\noperator *(a: V, k: f64) -> V !{}:\n    return V(x=a.x * k)\n\noperator ==(a: V, b: V) -> bool !{}:\n    return a.x == b.x\n\ndef main() -> str !{}:\n    a = V(x=2.0)\n    b = V(x=3.0)\n    s = a + b\n    d = a * 4.0\n    return \"sum=\" + str(s.x) + \" scale=\" + str(d.x) + \" eq=\" + str(a + b == V(x=5.0))\n";
    let out = run(src).unwrap();
    assert!(out.contains("sum=5.0"), "{out}");
    assert!(out.contains("scale=8.0"), "{out}");
    assert!(out.contains("eq=true"), "{out}");
}

#[test]
fn complex_arithmetic() {
    assert_eq!(eval("int", "2 ** 10").unwrap(), "1024");
    assert_eq!(eval("int", "(-7) % 3").unwrap(), "2");
    assert_eq!(eval("int", "3 + 4 * 2 - 1").unwrap(), "10");
    assert_eq!(eval("f64", "7 / 2").unwrap(), "3.5");
    assert_eq!(eval("f64", "3 + 0.5").unwrap(), "3.5");
    assert_eq!(eval("int", "((1 + 2) * (3 + 4)) % 5").unwrap(), "1");
}

#[test]
fn long_strings_remain_exact_in_semantic_text_operations() {
    let src = r#"def main() -> bool !{}:
    s = "abcdef".repeat(12000)
    decoded = json.decode("{\"payload\":\"" + s + "\"}")
    list_joined = ["left", s, "right"].join("|")
    str_joined = ",".join([s, s])
    formatted = f"{s}"
    before = s + "a"
    after = s + "b"
    ordered = [after, before]
    ordered.sort()
    return str(s) == s and decoded["payload"] == s and len(list_joined) == len(s) + 11 and len(str_joined) == len(s) * 2 + 1 and formatted == s and ordered[0] == before and hash(before) != hash(after)
"#;
    assert_eq!(run(src).unwrap(), "true");
}

#[test]
fn string_operations_reject_non_string_operands() {
    for body in [
        r#""-".join(["a", 1])"#,
        r#"["a", 1].join("-")"#,
        r#""abc".replace(1, "x")"#,
    ] {
        let error = eval("str", body).unwrap_err();
        assert!(error.contains("TypeError"), "{body}: {error}");
    }
}
