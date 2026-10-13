//! Which declaration kinds carry a `pub` marker (LANGUAGE §5.18).
//!
//! Module-private-by-default is only a real rule if every declaration that
//! binds an importable name can be marked. These tests pin that: the kinds that
//! bind a name accept `pub` and record it, and the two that bind no importable
//! name reject `pub` outright rather than accepting a marker and dropping it.

use sema_core::ast::DeclKind;
use sema_core::parser;

fn parse(src: &str) -> Result<Vec<DeclKind>, String> {
    parser::parse(src)
        .map(|module| module.decls.into_iter().map(|decl| decl.kind).collect())
        .map_err(|error| error.message)
}

/// Is the single declaration in `src` marked public?
fn is_pub(src: &str) -> bool {
    match parse(src).expect("parses").pop().expect("one declaration") {
        DeclKind::Def(def) | DeclKind::Provide(def, _) => def.pub_,
        DeclKind::Agent(agent) => agent.callable.pub_,
        DeclKind::Circuit(circuit) => circuit.callable.pub_,
        DeclKind::Struct(decl) => decl.pub_,
        DeclKind::Enum(decl) => decl.pub_,
        DeclKind::Trait(decl) | DeclKind::Suite(decl) => decl.pub_,
        DeclKind::Model { pub_, .. } => pub_,
        DeclKind::Bridge(decl) => decl.pub_,
        DeclKind::Equation(decl) => decl.pub_,
        DeclKind::Import { pub_, .. } => pub_,
        other => panic!("declaration kind carries no visibility marker: {other:?}"),
    }
}

#[test]
fn every_importable_declaration_kind_records_pub() {
    for src in [
        "pub def f() -> int !{}:\n    return 1\n",
        "pub struct S:\n    x: int\n",
        "pub enum E:\n    A\n",
        "pub trait T:\n    def m(self) -> int\n",
        "pub model writer = model(\"gpt\", role=\"generator\")\n",
        "pub bridge python.inline calc from \"foreign/calc.py\":\n    def go(x: int) -> int !{ffi.call}\n",
        "pub equation area(r):\n    area := r\n",
        "pub policy Guard:\n    allow model.invoke\n",
        "pub from other import Name\n",
        "pub import other as o\n",
    ] {
        assert!(is_pub(src), "`pub` was dropped by: {src}");
    }
}

#[test]
fn the_same_declarations_default_to_private() {
    for src in [
        "def f() -> int !{}:\n    return 1\n",
        "struct S:\n    x: int\n",
        "enum E:\n    A\n",
        "model writer = model(\"gpt\", role=\"generator\")\n",
        "equation area(r):\n    area := r\n",
        "from other import Name\n",
    ] {
        assert!(!is_pub(src), "unmarked declaration reported public: {src}");
    }
}

#[test]
fn pub_is_rejected_on_declarations_that_bind_no_importable_name() {
    // `operator` dispatches on its symbol and `theorem` is a static proof
    // obligation with no runtime value, so neither can be imported. Accepting
    // and silently ignoring `pub` there would make the privacy rule a lie.
    for src in [
        "pub operator +(a: int, b: int) -> int !{}:\n    return a\n",
        "pub simulate operator *(a: int, b: int) -> int !{}:\n    return a\n",
        "pub theorem trivial(x):\n    x = x\n",
    ] {
        let error = parse(src).expect_err("`pub` must be rejected");
        assert!(
            error.contains("cannot be `pub`"),
            "unexpected error for {src:?}: {error}"
        );
    }
}

#[test]
fn those_declarations_still_parse_without_pub() {
    for src in [
        "operator +(a: int, b: int) -> int !{}:\n    return a\n",
        "theorem trivial(x):\n    x = x\n",
    ] {
        parse(src).unwrap_or_else(|error| panic!("{src:?} should parse: {error}"));
    }
}

#[test]
fn pub_rejects_augmented_assignment_and_names_the_rule() {
    // `pub X += 1` desugars to `X = X + 1`; it rebinds, it declares nothing.
    for src in [
        "mut X = 1\npub X += 1\n",
        "mut X = 1\npub X -= 1\n",
        "mut X = 1\npub X //= 2\n",
    ] {
        let error = parse(src).expect_err("`pub NAME op= expr` must be rejected");
        assert!(
            error.contains("cannot export an augmented assignment"),
            "unexpected error for {src:?}: {error}"
        );
    }
    parse("mut X = 1\nX += 1\npub Y = X\n").expect("a plain export still parses");
}

#[test]
fn pub_mut_gets_a_targeted_message() {
    let error = parse("pub mut COUNT = 0\n").expect_err("`pub mut` must be rejected");
    assert!(
        error.contains("`pub mut` is not allowed") && error.contains("immutable"),
        "unexpected error: {error}"
    );
}
