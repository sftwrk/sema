//! Parentheses terminate comparison-chain parsing.

use sema_core::ast::{BinOp, DeclKind, ExprKind, StmtKind};
use sema_core::parser::parse;

fn returned(source: &str) -> ExprKind {
    let module = parse(source).unwrap();
    let DeclKind::Def(function) = &module.decls[0].kind else {
        panic!("expected function declaration");
    };
    let StmtKind::Return(Some(value)) = &function.body[0].kind else {
        panic!("expected returned expression");
    };
    value.kind.clone()
}

#[test]
fn grouped_comparison_is_an_operand_but_an_ungrouped_sequence_is_a_chain() {
    let grouped = returned("def f() -> bool !{}:\n    return (1 < 2) == true\n");
    let ExprKind::Binary { op, left, .. } = grouped else {
        panic!("expected outer equality");
    };
    assert_eq!(op, BinOp::Eq);
    assert!(matches!(left.kind, ExprKind::Binary { op: BinOp::Lt, .. }));

    let chained = returned("def f() -> bool !{}:\n    return 1 < 2 < 3\n");
    assert!(matches!(chained, ExprKind::Binary { op: BinOp::And, .. }));
}
