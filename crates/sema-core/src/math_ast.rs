//! AST for `equation` blocks (LANGUAGE §5.28). Kept separate from the
//! general AST: math notation has its own operator space (`^` = power,
//! quantifiers, big operators, binders) and lowers to the runtime's native
//! math kernels rather than through ordinary expression evaluation.

use crate::ast::Param;
use crate::span::Span;

#[derive(Debug, Clone)]
pub struct EquationDef {
    pub span: Span,
    pub pub_: bool,
    pub name: String,
    pub params: Vec<Param>,
    pub ret: Option<crate::ast::Type>,
    pub body: Vec<EqItem>,
}

/// `theorem name(params): eq_block` — a proposition written in equation
/// notation and discharged through the Lean 4 bridge (LANGUAGE D109).
///
/// Deliberately not an `EquationDef` with a `Prop` return type: a theorem has
/// no value and no return type, and its body must reduce to exactly one
/// proposition. Keeping it a distinct node means the elaborator never has to
/// guess whether an equation body was meant as a value or as a claim.
#[derive(Debug, Clone)]
pub struct TheoremDef {
    pub span: Span,
    pub name: String,
    pub params: Vec<Param>,
    pub body: Vec<EqItem>,
}

#[derive(Debug, Clone)]
pub struct EqItem {
    pub span: Span,
    pub kind: EqItemKind,
}

#[derive(Debug, Clone)]
pub enum EqItemKind {
    /// `name := expr` / `name(params) := expr` — definitional binding.
    Define {
        name: String,
        params: Option<Vec<Param>>,
        expr: MathExpr,
    },
    Return(MathExpr),
    Expr(MathExpr),
}

#[derive(Debug, Clone)]
pub struct MathExpr {
    pub span: Span,
    pub kind: MathKind,
}

#[derive(Debug, Clone)]
pub struct Binder {
    pub span: Span,
    pub var: String,
    /// Domain expression: set, list, range `a..b`, `[a, b]` interval (in
    /// binder position brackets mean interval), or a descriptor call like
    /// `Reals(n)`.
    pub domain: MathExpr,
}

#[derive(Debug, Clone)]
pub enum MathKind {
    /// Integer literal on the `i64` fast path. Literals outside `i64` lower to
    /// `BigInt`; the two constructors are canonical and never overlap.
    Int(i64),
    /// Integer literal outside the `i64` fast path. The canonical decimal text
    /// (underscores stripped, ≤ 4,300 source digits by the lexer) is preserved
    /// so the parser never truncates; the equation engine constructs the
    /// arbitrary-precision value under the 16,384-bit resource ceiling.
    BigInt(String),
    /// Decimal or scientific-notation source literal (`0.1`, `1.5e3`).
    /// Equation number literals are exact rationals (LANGUAGE §5.28), so the
    /// canonical source text is preserved and lowered to an exact rational at
    /// evaluation; ordinary (non-equation) floats remain IEEE f64.
    Decimal(String),
    Bool(bool),
    /// A string literal in an equation — a symbolic variable name (§5.31).
    Str(String),
    /// ∞
    Infinity,
    Name(String),
    Attr {
        obj: Box<MathExpr>,
        name: String,
    },
    Index {
        obj: Box<MathExpr>,
        index: Box<MathExpr>,
    },
    Call {
        func: Box<MathExpr>,
        args: Vec<MathExpr>,
    },
    List(Vec<MathExpr>),
    Tuple(Vec<MathExpr>),
    SetLit(Vec<MathExpr>),
    /// `{ x ∈ D : P(x) }`
    SetBuilder {
        binder: Box<Binder>,
        pred: Box<MathExpr>,
    },
    /// Integer range `a..b` (half-open, like slice bounds).
    Range {
        lo: Box<MathExpr>,
        hi: Box<MathExpr>,
    },
    /// Continuous interval `[a, b]` in binder/bound position.
    Interval {
        lo: Box<MathExpr>,
        hi: Box<MathExpr>,
    },
    Unary {
        op: MathUnary,
        expr: Box<MathExpr>,
    },
    Binary {
        op: MathBin,
        left: Box<MathExpr>,
        right: Box<MathExpr>,
    },
    /// `|x|`
    Abs(Box<MathExpr>),
    /// `‖x‖` / `‖x‖_p`
    Norm {
        expr: Box<MathExpr>,
        p: Option<Box<MathExpr>>,
    },
    /// `⟨x, y⟩`
    Inner(Box<MathExpr>, Box<MathExpr>),
    /// Σ/Π/⋃/⋂ with `_{binder}` (and optional `^{upper}` when the binder is
    /// `i = lo` form).
    BigOp {
        op: BigOpKind,
        binder: Box<Binder>,
        body: Box<MathExpr>,
    },
    /// `∫_{a}^{b} body d<var>`
    Integral {
        var: String,
        lo: Box<MathExpr>,
        hi: Box<MathExpr>,
        body: Box<MathExpr>,
    },
    /// ∀ / ∃ / ∃! binder : predicate
    Quant {
        q: QuantKind,
        binder: Box<Binder>,
        pred: Box<MathExpr>,
    },
    /// min/max/argmin/argmax/sup/inf with optional binder and `s.t.` tail.
    Opt {
        op: OptKind,
        binder: Option<Box<Binder>>,
        body: Box<MathExpr>,
        constraints: Vec<MathExpr>,
    },
    /// ∇f / ∇f(args) / jacobian(f) / hessian(f) / ∇²f / Δf / ∂f/∂x / d/dx f
    Diff {
        op: DiffKind,
        target: Box<MathExpr>,
    },
    /// `lim_{x → a} body` — ASCII `lim(x -> a) body`.
    Limit {
        var: String,
        to: Box<MathExpr>,
        body: Box<MathExpr>,
    },
    /// Postfix `^T`.
    Transpose(Box<MathExpr>),
    /// Postfix `!`.
    Factorial(Box<MathExpr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathUnary {
    Neg,
    Not,
    Sqrt,
    Cbrt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MathBin {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Mod,
    Pow,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Xor,
    Implies,
    Iff,
    In,
    NotIn,
    Subset,
    SubsetEq,
    Superset,
    Union,
    Inter,
    SetDiff,
    SymDiff,
    Compose,
    Hadamard,
    Kron,
    Cross,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BigOpKind {
    Sum,
    Prod,
    UnionN,
    InterN,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantKind {
    Forall,
    Exists,
    ExistsUnique,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptKind {
    Min,
    Max,
    Argmin,
    Argmax,
    Sup,
    Inf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffKind {
    Grad,
    /// ∂f/∂x — the named variable.
    Partial(String),
    /// d/dx f — the named variable.
    Deriv(String),
    Jacobian,
    Hessian,
    Laplacian,
}

/// Name position matters: native kernels are callable, not ordinary values.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum NameRole {
    Value,
    Call,
    Compose,
}

/// Visit evaluated names with lexical binder information. Quoted symbolic
/// strings are deliberately not names. Domain/bound expressions run outside
/// the binder; the body runs inside it.
pub fn visit_names(
    expr: &MathExpr,
    bound: &[String],
    visit: &mut impl FnMut(&str, Span, bool, NameRole),
) {
    struct Scope<'a> {
        names: &'a [String],
        parent: Option<&'a Scope<'a>>,
    }
    impl Scope<'_> {
        fn contains(&self, name: &str) -> bool {
            self.names.iter().any(|n| n == name) || self.parent.is_some_and(|p| p.contains(name))
        }
    }
    fn walk(
        e: &MathExpr,
        scope: &Scope<'_>,
        role: NameRole,
        visit: &mut impl FnMut(&str, Span, bool, NameRole),
    ) {
        match &e.kind {
            MathKind::Name(name) => visit(name, e.span, scope.contains(name), role),
            MathKind::Attr { obj, name } => {
                if let MathKind::Name(root) = &obj.kind {
                    visit(
                        &format!("{root}.{name}"),
                        e.span,
                        scope.contains(root),
                        role,
                    );
                } else {
                    walk(obj, scope, NameRole::Value, visit);
                }
            }
            MathKind::Call { func, args } => {
                walk(func, scope, NameRole::Call, visit);
                for arg in args {
                    walk(arg, scope, NameRole::Value, visit);
                }
            }
            MathKind::Binary { op, left, right } => {
                let role = if *op == MathBin::Compose {
                    NameRole::Compose
                } else {
                    NameRole::Value
                };
                walk(left, scope, role, visit);
                walk(right, scope, role, visit);
            }
            MathKind::Index { obj, index } => {
                walk(obj, scope, NameRole::Value, visit);
                walk(index, scope, NameRole::Value, visit);
            }
            MathKind::List(items) | MathKind::Tuple(items) | MathKind::SetLit(items) => {
                for item in items {
                    walk(item, scope, NameRole::Value, visit);
                }
            }
            MathKind::Unary { expr, .. }
            | MathKind::Abs(expr)
            | MathKind::Transpose(expr)
            | MathKind::Factorial(expr) => walk(expr, scope, NameRole::Value, visit),
            MathKind::Norm { expr, p } => {
                walk(expr, scope, NameRole::Value, visit);
                if let Some(p) = p {
                    walk(p, scope, NameRole::Value, visit);
                }
            }
            MathKind::Inner(a, b)
            | MathKind::Range { lo: a, hi: b }
            | MathKind::Interval { lo: a, hi: b } => {
                walk(a, scope, NameRole::Value, visit);
                walk(b, scope, NameRole::Value, visit);
            }
            MathKind::SetBuilder { binder, pred }
            | MathKind::Quant { binder, pred, .. }
            | MathKind::BigOp {
                binder, body: pred, ..
            } => {
                walk(&binder.domain, scope, NameRole::Value, visit);
                let child = Scope {
                    names: std::slice::from_ref(&binder.var),
                    parent: Some(scope),
                };
                walk(pred, &child, NameRole::Value, visit);
            }
            MathKind::Integral { var, lo, hi, body } => {
                walk(lo, scope, NameRole::Value, visit);
                walk(hi, scope, NameRole::Value, visit);
                let child = Scope {
                    names: std::slice::from_ref(var),
                    parent: Some(scope),
                };
                walk(body, &child, NameRole::Value, visit);
            }
            MathKind::Limit { var, to, body } => {
                walk(to, scope, NameRole::Value, visit);
                let child = Scope {
                    names: std::slice::from_ref(var),
                    parent: Some(scope),
                };
                walk(body, &child, NameRole::Value, visit);
            }
            MathKind::Opt {
                binder,
                body,
                constraints,
                ..
            } => {
                if let Some(binder) = binder {
                    walk(&binder.domain, scope, NameRole::Value, visit);
                    let child = Scope {
                        names: std::slice::from_ref(&binder.var),
                        parent: Some(scope),
                    };
                    walk(body, &child, NameRole::Value, visit);
                    for expr in constraints {
                        walk(expr, &child, NameRole::Value, visit);
                    }
                } else {
                    walk(body, scope, NameRole::Value, visit);
                    for expr in constraints {
                        walk(expr, scope, NameRole::Value, visit);
                    }
                }
            }
            MathKind::Diff { op, target } => {
                if let DiffKind::Partial(name) | DiffKind::Deriv(name) = op {
                    visit(name, e.span, scope.contains(name), NameRole::Value);
                }
                walk(target, scope, NameRole::Value, visit);
            }
            MathKind::Int(_)
            | MathKind::BigInt(_)
            | MathKind::Decimal(_)
            | MathKind::Bool(_)
            | MathKind::Str(_)
            | MathKind::Infinity => {}
        }
    }
    walk(
        expr,
        &Scope {
            names: bound,
            parent: None,
        },
        NameRole::Value,
        visit,
    );
}
