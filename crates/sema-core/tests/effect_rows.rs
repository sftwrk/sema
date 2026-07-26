//! §3.6 effect-row surface: the `!{*}` wildcard row, the pure `!{}` row, the
//! omitted (inferred) row, and the `ported def ... from "..."` source path
//! recorded on `FnDef`.
//!
//! These three states used to be a `Some` row holding one star-path `Effect`,
//! `Some(vec![])`, and `None`. They are now [`EffectRow`]'s three variants, so
//! the assertions below check variants rather than the shape of an `Option`.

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
    assert!(d.effects.is_wildcard(), "!{{*}} must be a wildcard row");
    // The row is written, so it is not the inferred one, and it enumerates
    // nothing — "everything" is not a list of effects.
    assert!(d.effects.is_declared());
    assert!(d.effects.declared().is_none());
    assert!(
        d.effects.wildcard_span().is_some(),
        "the `*` keeps its span"
    );
}

#[test]
fn empty_row_is_pure_not_wildcard() {
    let d = first_def("def f(x: int) -> int !{}:\n    return x\n");
    let effects = d.effects.declared().expect("declared empty row");
    assert!(effects.is_empty());
    assert!(!d.effects.is_wildcard(), "!{{}} is pure, never a wildcard");
    assert!(d.effects.is_explicitly_pure());
}

#[test]
fn omitted_row_is_inferred() {
    let d = first_def("def f(x: int) -> int:\n    return x\n");
    assert!(
        d.effects.is_inferred(),
        "an omitted row is inferred, not a wildcard and not pure"
    );
    assert!(!d.effects.is_wildcard());
    assert!(!d.effects.is_explicitly_pure());
}

#[test]
fn wildcard_can_mix_with_named_effects() {
    // `!{*, fs.read}` still reads as a wildcard row (the star dominates, and now
    // subsumes: a row that grants everything enumerates nothing).
    let d = first_def("def f(x: int) -> int !{*, fs.read}:\n    return x\n");
    assert!(d.effects.is_wildcard());
    assert!(d.effects.declared().is_none());
}

#[test]
fn ported_def_records_its_source_path() {
    let d = first_def(
        "ported def lev(a: str, b: str) -> int from \"vendor/lev.py\":\n    ensure result >= 0\n",
    );
    assert_eq!(d.from.as_deref(), Some("vendor/lev.py"));
    assert!(
        d.effects.is_inferred(),
        "a ported def derives its row from the port"
    );
}
