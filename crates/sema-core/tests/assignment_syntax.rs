//! Statement-position assignment surface: augmented assignment desugars to a
//! plain `Assign` in the parser, and `assert` is rejected with its fix-it
//! (LANGUAGE §2, §3.8, §5.4).

use sema_core::ast::{AssignTarget, BinOp, DeclKind, ExprKind, Stmt, StmtKind};
use sema_core::parser::{parse, ASSERT_REJECTED};

fn body(source: &str) -> Vec<Stmt> {
    let module = parse(source).unwrap_or_else(|e| panic!("{}: {source}", e.message));
    let DeclKind::Def(function) = &module.decls[0].kind else {
        panic!("expected function declaration");
    };
    function.body.clone()
}

fn parse_error(source: &str) -> String {
    match parse(source) {
        Ok(_) => panic!("expected a parse error: {source}"),
        Err(error) => error.message,
    }
}

#[test]
fn every_augmented_operator_desugars_to_a_plain_assignment() {
    for (op, expected) in [
        ("+=", BinOp::Add),
        ("-=", BinOp::Sub),
        ("*=", BinOp::Mul),
        ("/=", BinOp::Div),
        ("//=", BinOp::FloorDiv),
        ("%=", BinOp::Mod),
    ] {
        let source = format!("def f() -> None !{{}}:\n    mut x = 1\n    x {op} 2\n");
        let stmts = body(&source);
        let StmtKind::Assign {
            mut_,
            target,
            ty,
            value,
        } = &stmts[1].kind
        else {
            panic!("{op}: expected an assignment, got {:?}", stmts[1].kind);
        };
        assert!(!mut_, "{op}");
        assert!(ty.is_none(), "{op}");
        assert!(matches!(target, AssignTarget::Name(n) if n == "x"), "{op}");
        let ExprKind::Binary {
            op: got,
            left,
            right,
        } = &value.kind
        else {
            panic!("{op}: expected a binary value");
        };
        assert_eq!(*got, expected, "{op}");
        assert!(matches!(&left.kind, ExprKind::Name(n) if n == "x"), "{op}");
        assert!(matches!(right.kind, ExprKind::Lit(_)), "{op}");
        // The desugared statement keeps the whole source statement's span.
        let span = stmts[1].span;
        let text = &source[span.start as usize..span.end as usize];
        assert_eq!(text.trim_end(), format!("x {op} 2"), "{op}");
    }
}

#[test]
fn augmented_assignment_accepts_attribute_index_and_slice_targets() {
    let stmts = body(
        "def f(p: P, xs: list[int]) -> None !{}:\n    p.count += 1\n    xs[0] *= 3\n    xs[0:1] += [9]\n",
    );
    for stmt in &stmts {
        let StmtKind::Assign { target, value, .. } = &stmt.kind else {
            panic!("expected an assignment, got {:?}", stmt.kind);
        };
        let AssignTarget::Expr(target) = target else {
            panic!("expected a mutation target");
        };
        let ExprKind::Binary { left, .. } = &value.kind else {
            panic!("expected a binary value");
        };
        assert_eq!(
            left.span, target.span,
            "the left operand is the target expression"
        );
        assert_eq!(
            std::mem::discriminant(&left.kind),
            std::mem::discriminant(&target.kind)
        );
    }
}

#[test]
fn augmented_assignment_rejects_patterns_mut_and_annotations() {
    for (source, needle) in [
        (
            "def f() -> None !{}:\n    (a, b) += (1, 2)\n",
            "cannot target a destructuring pattern",
        ),
        (
            "def f() -> None !{}:\n    a, b += 1\n",
            "cannot target a destructuring pattern",
        ),
        (
            "def f() -> None !{}:\n    _ += 1\n",
            "cannot target a destructuring pattern",
        ),
        (
            "def f() -> None !{}:\n    mut x += 1\n",
            "augmented assignment cannot declare one",
        ),
        (
            "def f() -> None !{}:\n    x: int += 1\n",
            "cannot carry a type annotation",
        ),
        (
            "def f() -> None !{}:\n    f() += 1\n",
            "cannot target a destructuring pattern",
        ),
        (
            "def f() -> None !{}:\n    1 += 1\n",
            "invalid augmented-assignment target",
        ),
    ] {
        let message = parse_error(source);
        assert!(message.contains(needle), "{source:?}: {message}");
    }
}

#[test]
fn augmented_operators_are_statement_only() {
    // `+=` is not an expression operator: no existing expression changes meaning.
    let message = parse_error("def f() -> int !{}:\n    return x += 1\n");
    assert!(!message.is_empty());
    let message = parse_error("def f() -> None !{}:\n    g(x += 1)\n");
    assert!(!message.is_empty());
}

#[test]
fn assert_is_a_parse_error_with_the_fix_it_everywhere() {
    for source in [
        "def f() -> None !{}:\n    assert 1 == 1\n",
        "def f() -> None !{}:\n    assert(1 == 1)\n",
        "def f() -> None !{}:\n    assert not false\n",
        "def f() -> None !{}:\n    if true:\n        assert x, \"msg\"\n",
        "assert 1 == 1\n",
        "test \"t\":\n    assert 1 == 1\n",
    ] {
        let message = parse_error(source);
        assert_eq!(message, ASSERT_REJECTED, "{source:?}");
    }
    assert!(
        ASSERT_REJECTED.contains("`ensure <cond>`") && ASSERT_REJECTED.contains("`check <cond>`")
    );
}
