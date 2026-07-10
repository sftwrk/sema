//! §3.6 effect-row surface: the `!{*}` wildcard entry, the pure `!{}` row, and
//! the `ported def ... from "..."` source path recorded on `FnDef`.

use sema_core::ast::*;
use sema_core::parser::parse;

fn first_def(src: &str) -> FnDef {
    let module = parse(src).unwrap_or_else(|e| panic!("parse failed: {}", e.message));
    for decl in module.decls {
        if let DeclKind::Def(d) = decl.kind {
            return *d;
        }
    }
    panic!("no def found in:\n{src}");
}

#[test]
fn wildcard_row_parses_and_is_detected() {
    let d = first_def("def f(x: int) -> int !{*}:\n    return x\n");
    let effects = d.effects.expect("declared row");
    assert!(row_is_wildcard(&effects), "!{{*}} must be a wildcard row");
    assert!(effects[0].is_wildcard());
}

#[test]
fn empty_row_is_pure_not_wildcard() {
    let d = first_def("def f(x: int) -> int !{}:\n    return x\n");
    let effects = d.effects.expect("declared empty row");
    assert!(effects.is_empty());
    assert!(
        !row_is_wildcard(&effects),
        "!{{}} is pure, never a wildcard"
    );
}

#[test]
fn omitted_row_is_none() {
    let d = first_def("def f(x: int) -> int:\n    return x\n");
    assert!(
        d.effects.is_none(),
        "an omitted row is None (inferred), not a wildcard"
    );
}

#[test]
fn wildcard_can_mix_with_named_effects() {
    // `!{*, fs.read}` still reads as a wildcard row (the star dominates).
    let d = first_def("def f(x: int) -> int !{*, fs.read}:\n    return x\n");
    assert!(row_is_wildcard(&d.effects.unwrap()));
}

#[test]
fn ported_def_records_its_source_path() {
    let d = first_def(
        "ported def lev(a: str, b: str) -> int from \"vendor/lev.py\":\n    ensure result >= 0\n",
    );
    assert_eq!(d.from.as_deref(), Some("vendor/lev.py"));
    assert!(
        d.effects.is_none(),
        "a ported def derives its row from the port"
    );
}
