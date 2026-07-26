//! `theorem` is a soft keyword: `theorem Name(` at declaration position opens a
//! proposition written in equation notation, and every other use of the word
//! stays an ordinary identifier.

use sema_core::ast::DeclKind;
use sema_core::math_ast::{EqItemKind, MathBin, MathKind};
use sema_core::parser::parse;

#[test]
fn theorem_declaration_parses_with_typed_params_and_an_equation_body() {
    // `⟹` is the long-arrow spelling the lexer normalizes to `⇒`.
    let module = parse("theorem succ_bound(x: int, y: int):\n    x < y ⟹ x + 1 ≤ y\n").unwrap();
    let DeclKind::Theorem(def) = &module.decls[0].kind else {
        panic!(
            "expected a theorem declaration, got {:?}",
            module.decls[0].kind
        );
    };
    assert_eq!(def.name, "succ_bound");
    assert_eq!(def.params.len(), 2);
    assert_eq!(def.params[1].name, "y");
    let [item] = def.body.as_slice() else {
        panic!("expected one body item");
    };
    let EqItemKind::Expr(expression) = &item.kind else {
        panic!("expected a bare proposition");
    };
    assert!(matches!(
        expression.kind,
        MathKind::Binary {
            op: MathBin::Implies,
            ..
        }
    ));
}

#[test]
fn long_and_short_arrow_spellings_agree() {
    for source in [
        "theorem shift(x: int):\n    x < 0 ⇒ x ≤ 0\n",
        "theorem shift(x: int):\n    x < 0 ⟹ x ≤ 0\n",
        "theorem shift(x: int):\n    x < 0 implies x ≤ 0\n",
    ] {
        let module = parse(source).unwrap();
        let DeclKind::Theorem(def) = &module.decls[0].kind else {
            panic!("expected a theorem declaration");
        };
        let EqItemKind::Expr(expression) = &def.body[0].kind else {
            panic!("expected a bare proposition");
        };
        assert!(matches!(
            expression.kind,
            MathKind::Binary {
                op: MathBin::Implies,
                ..
            }
        ));
    }
}

#[test]
fn theorem_body_accepts_quantifiers_and_return_items() {
    let module = parse("theorem in_range(n: int):\n    return ∀ i ∈ 0..n : i < n\n").unwrap();
    let DeclKind::Theorem(def) = &module.decls[0].kind else {
        panic!("expected a theorem declaration");
    };
    let EqItemKind::Return(expression) = &def.body[0].kind else {
        panic!("expected a return item");
    };
    assert!(matches!(expression.kind, MathKind::Quant { .. }));
}

#[test]
fn theorem_remains_usable_as_an_ordinary_identifier() {
    // No `Name(` head, so the soft keyword must not fire: these are a binding,
    // a call argument, and a parameter name respectively.
    let module = parse(
        "theorem = 3\n\ndef cite(theorem: str) -> str !{}:\n    return theorem\n\ndef main() -> str !{}:\n    return cite(\"lemma\")\n",
    )
    .unwrap();
    assert!(matches!(module.decls[0].kind, DeclKind::Stmt(_)));
    let DeclKind::Def(def) = &module.decls[1].kind else {
        panic!("expected a def");
    };
    assert_eq!(def.params[0].name, "theorem");
}

#[test]
fn theorem_without_a_parenthesized_head_is_not_a_declaration() {
    // `theorem foo` (no `(`) keeps the identifier reading, matching `equation`.
    let module = parse("theorem = 1\nresult = theorem + 1\n").unwrap();
    assert!(module
        .decls
        .iter()
        .all(|decl| matches!(decl.kind, DeclKind::Stmt(_))));
}
