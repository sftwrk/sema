//! Values and errors for the equation engine (LANGUAGE §5.28). Numbers,
//! vectors/matrices (dense f64, row-major), sets/lists/tuples, callable
//! equation functions, and `Approx` results from iterative solvers.

use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use sema_core::math_ast::{EqItem, MathExpr};

#[derive(Clone)]
pub enum MathValue {
    Int(i64),
    Num(f64),
    Bool(bool),
    Vector(Vec<f64>),
    /// Row-major dense matrix.
    Matrix {
        rows: usize,
        cols: usize,
        data: Vec<f64>,
    },
    Set(Vec<MathValue>),
    List(Vec<MathValue>),
    Tuple(Vec<MathValue>),
    Func(Rc<FuncVal>),
    /// A symbolic expression (§5.31): built by arithmetic on a `sym("x")` and
    /// manipulated by simplify/expand/diff/solve/factor.
    Sym(Rc<crate::symbolic::Sym>),
    /// A trusted-checker outcome. Models/CAS passes may propose a certificate,
    /// but only the proof checker constructs `Proved`.
    Proof(crate::proof::ProofResult),
    /// An iterative-solver result: the language never launders an approximation
    /// as an exact value, so these carry method + convergence provenance.
    Approx {
        value: Box<MathValue>,
        residual: f64,
        converged: bool,
        method: String,
        iterations: u32,
    },
}

/// A callable defined by an equation (top-level `equation f(..):` or a local
/// `f(x) := ...`). Pure by construction (§5.28).
pub struct FuncVal {
    pub params: Vec<String>,
    pub param_types: Vec<Option<sema_core::ast::Type>>,
    pub ret: Option<sema_core::ast::Type>,
    pub body: FuncBody,
}

pub enum FuncBody {
    /// `f(x) := <expr>`
    Expr(MathExpr),
    /// `equation f(..): <items>`
    Block(Vec<EqItem>),
}

#[derive(Debug, Clone)]
pub enum MathError {
    NotDifferentiable { at: String },
    ShapeError { expected: String, got: String },
    UnboundedDomain,
    Diverged { residual: f64 },
    NotImplemented { atlas: String, symbol: String },
    Undefined { name: String },
    DomainError { msg: String },
    ResourceLimit { msg: String },
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MathError::NotDifferentiable { at } => write!(f, "NotDifferentiable: {at}"),
            MathError::ShapeError { expected, got } => {
                write!(f, "ShapeError: expected {expected}, got {got}")
            }
            MathError::UnboundedDomain => write!(
                f,
                "UnboundedDomain: quantifier/aggregate needs a finite domain"
            ),
            MathError::Diverged { residual } => write!(f, "Diverged: residual {residual:.3e}"),
            MathError::NotImplemented { atlas, symbol } => {
                write!(f, "NotImplemented: {symbol} (atlas {atlas})")
            }
            MathError::Undefined { name } => write!(f, "Undefined: {name}"),
            MathError::DomainError { msg } => write!(f, "DomainError: {msg}"),
            MathError::ResourceLimit { msg } => write!(f, "ResourceLimit: {msg}"),
        }
    }
}

impl MathValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            MathValue::Int(i) => Some(*i as f64),
            MathValue::Num(n) => Some(*n),
            MathValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            MathValue::Approx { value, .. } => value.as_f64(),
            MathValue::Sym(s) => s.eval(&std::collections::BTreeMap::new()),
            _ => None,
        }
    }

    /// Return an exact rational only when this value is carried in the exact
    /// lane.  This intentionally excludes `Num` and symbolic approximations so
    /// arithmetic dispatch cannot silently turn floating-point work into CAS
    /// work.
    pub(crate) fn exact_rational(&self) -> Option<BigRational> {
        match self {
            MathValue::Int(value) => Some(BigRational::from_integer(BigInt::from(*value))),
            MathValue::Sym(value) => value.exact_value().cloned(),
            _ => None,
        }
    }

    /// Compare represented scalar values without first rounding exact values to
    /// `f64`.  Finite floats are converted to their exact binary rationals, so a
    /// large QQ value remains distinguishable from the adjacent float.
    pub(crate) fn numeric_cmp(&self, other: &MathValue) -> Option<Ordering> {
        scalar_comparison_rational(self)?.partial_cmp(&scalar_comparison_rational(other)?)
    }

    /// Interpret as a dense vector of f64 (Vector, or a numeric List).
    pub fn as_vector(&self) -> Option<Vec<f64>> {
        match self {
            MathValue::Vector(v) => Some(v.clone()),
            MathValue::List(items) => items.iter().map(|x| x.as_f64()).collect(),
            MathValue::Approx { value, .. } => value.as_vector(),
            _ => None,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            MathValue::Int(_) => "int",
            MathValue::Num(_) => "num",
            MathValue::Bool(_) => "bool",
            MathValue::Vector(_) => "vector",
            MathValue::Matrix { .. } => "matrix",
            MathValue::Set(_) => "set",
            MathValue::List(_) => "list",
            MathValue::Tuple(_) => "tuple",
            MathValue::Func(_) => "func",
            MathValue::Approx { .. } => "approx",
            MathValue::Sym(_) => "sym",
            MathValue::Proof(_) => "proof",
        }
    }

    pub fn display(&self) -> String {
        match self {
            MathValue::Int(i) => i.to_string(),
            MathValue::Num(n) => fmt_num(*n),
            MathValue::Bool(b) => b.to_string(),
            MathValue::Vector(v) => {
                format!(
                    "[{}]",
                    v.iter().map(|x| fmt_num(*x)).collect::<Vec<_>>().join(", ")
                )
            }
            MathValue::Matrix { rows, cols, data } => {
                let mut lines = Vec::new();
                for r in 0..*rows {
                    let row: Vec<String> =
                        (0..*cols).map(|c| fmt_num(data[r * cols + c])).collect();
                    lines.push(format!("[{}]", row.join(", ")));
                }
                format!("[{}]", lines.join(", "))
            }
            MathValue::Set(items) => {
                format!(
                    "{{{}}}",
                    items
                        .iter()
                        .map(|x| x.display())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            MathValue::List(items) => {
                format!(
                    "[{}]",
                    items
                        .iter()
                        .map(|x| x.display())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            MathValue::Tuple(items) => {
                format!(
                    "({})",
                    items
                        .iter()
                        .map(|x| x.display())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            MathValue::Func(_) => "<func>".to_string(),
            MathValue::Sym(s) => s.render(),
            MathValue::Proof(result) => match result {
                crate::proof::ProofResult::Proved { proof_ref, .. } => {
                    format!("Proved({proof_ref})")
                }
                crate::proof::ProofResult::Disproved { counterexample } => {
                    format!("Disproved({counterexample:?})")
                }
                crate::proof::ProofResult::Unknown { reason } => {
                    format!("Unknown({reason})")
                }
            },
            MathValue::Approx {
                value,
                converged,
                method,
                iterations,
                residual,
            } => {
                format!(
                    "Approx({}, method={method}, iters={iterations}, residual={residual:.2e}, converged={converged})",
                    value.display()
                )
            }
        }
    }

    /// Structural equality for set membership / `=` over concrete values.
    pub fn eq_val(&self, other: &MathValue) -> bool {
        match (self, other) {
            (MathValue::Int(a), MathValue::Int(b)) => a == b,
            (MathValue::Num(a), MathValue::Num(b)) => a == b,
            (MathValue::Int(integer), MathValue::Num(float))
            | (MathValue::Num(float), MathValue::Int(integer)) => exact_float(*float)
                .is_some_and(|value| value == BigRational::from_integer(BigInt::from(*integer))),
            (MathValue::Bool(a), MathValue::Bool(b)) => a == b,
            (MathValue::Sym(a), MathValue::Sym(b)) => symbolic_eq(a, b),
            (MathValue::Sym(symbol), value) | (value, MathValue::Sym(symbol)) => {
                symbolic_value_eq(symbol, value).unwrap_or(false)
            }
            (MathValue::Vector(a), MathValue::Vector(b)) => a == b,
            (
                MathValue::Matrix {
                    rows: ar,
                    cols: ac,
                    data: a,
                },
                MathValue::Matrix {
                    rows: br,
                    cols: bc,
                    data: b,
                },
            ) => ar == br && ac == bc && a == b,
            (MathValue::List(a), MathValue::List(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_val(y))
            }
            (MathValue::Set(a), MathValue::Set(b)) => {
                a.len() == b.len() && a.iter().all(|x| b.iter().any(|y| x.eq_val(y)))
            }
            (MathValue::Tuple(a), MathValue::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.eq_val(y))
            }
            (MathValue::Proof(a), MathValue::Proof(b)) => a == b,
            (MathValue::Approx { value: a, .. }, MathValue::Approx { value: b, .. }) => a.eq_val(b),
            _ => false,
        }
    }
}

fn scalar_comparison_rational(value: &MathValue) -> Option<BigRational> {
    match value {
        MathValue::Int(value) => Some(BigRational::from_integer(BigInt::from(*value))),
        MathValue::Num(value) => exact_float(*value),
        MathValue::Bool(value) => Some(BigRational::from_integer(BigInt::from(*value as u8))),
        MathValue::Sym(value) => match &**value {
            crate::symbolic::Sym::Exact(value) => Some(value.clone()),
            crate::symbolic::Sym::Approx(value) => exact_float(*value),
            _ => None,
        },
        MathValue::Approx { value, .. } => scalar_comparison_rational(value),
        _ => None,
    }
}

fn exact_float(value: f64) -> Option<BigRational> {
    value
        .is_finite()
        .then(|| BigRational::from_float(value))
        .flatten()
}

fn symbolic_eq(left: &crate::symbolic::Sym, right: &crate::symbolic::Sym) -> bool {
    match (left, right) {
        (crate::symbolic::Sym::Exact(a), crate::symbolic::Sym::Exact(b)) => a == b,
        (crate::symbolic::Sym::Approx(a), crate::symbolic::Sym::Approx(b)) => a == b,
        (crate::symbolic::Sym::Exact(exact), crate::symbolic::Sym::Approx(approx))
        | (crate::symbolic::Sym::Approx(approx), crate::symbolic::Sym::Exact(exact)) => {
            exact_float(*approx).is_some_and(|value| value == *exact)
        }
        _ => left.simplify() == right.simplify(),
    }
}

fn symbolic_value_eq(symbol: &crate::symbolic::Sym, value: &MathValue) -> Option<bool> {
    match (symbol, value) {
        (crate::symbolic::Sym::Exact(exact), MathValue::Int(integer)) => {
            Some(*exact == BigRational::from_integer(BigInt::from(*integer)))
        }
        (crate::symbolic::Sym::Exact(exact), MathValue::Num(float)) => {
            exact_float(*float).map(|value| value == *exact)
        }
        (crate::symbolic::Sym::Approx(approx), MathValue::Int(integer)) => exact_float(*approx)
            .map(|value| value == BigRational::from_integer(BigInt::from(*integer))),
        (crate::symbolic::Sym::Approx(approx), MathValue::Num(value)) => Some(approx == value),
        _ => None,
    }
}

impl fmt::Display for MathValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display())
    }
}

impl fmt::Debug for MathValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.display())
    }
}

/// Compact float rendering: integers without trailing zeros, else short.
pub fn fmt_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{n:.0}")
    } else {
        let s = format!("{n:.6}");
        let trimmed = s.trim_end_matches('0').trim_end_matches('.');
        trimmed.to_string()
    }
}
