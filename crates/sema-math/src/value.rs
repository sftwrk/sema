//! Values and errors for the equation engine (LANGUAGE §5.28). Numbers,
//! vectors/matrices (dense f64, row-major), sets/lists/tuples, callable
//! equation functions, and `Approx` results from iterative solvers.

use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, ToPrimitive, Zero};
use sema_core::math_ast::{EquationDef, MathExpr};

use crate::approx_domains::Complex64;

#[derive(Clone)]
pub enum MathValue {
    Int(i64),
    /// Exact scalar outside the `i64` fast path: an arbitrary-precision
    /// integer (denominator 1) or rational in canonical form (coprime,
    /// positive denominator). Canonical invariant: an integer that fits `i64`
    /// is always `Int`, never `Exact` — construct via `MathValue::exact`.
    /// This is the numeric exact lane; `Sym` remains the symbolic lane.
    Exact(BigRational),
    Num(f64),
    /// Finite complex scalar returned by complex equation kernels.
    Complex(Complex64),
    Bool(bool),
    Truth(MathTruth),
    Vector(Vec<f64>),
    /// Row-major dense matrix.
    Matrix {
        rows: usize,
        cols: usize,
        data: Vec<f64>,
    },
    /// Dense complex vector (finite `Complex64` components by construction).
    ComplexVector(Vec<Complex64>),
    /// Row-major dense complex matrix.
    ComplexMatrix {
        rows: usize,
        cols: usize,
        data: Vec<Complex64>,
    },
    /// Canonical validated CSR sparse matrix (shared, immutable).
    SparseMatrix(Rc<crate::sparse::CsrMatrix>),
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
    /// Bounded dense-real LP verdict. Non-optimal statuses keep absent fields
    /// absent instead of using NaN or a fabricated optimum.
    LinearProgram(crate::optimization::LpSolution),
    /// Bounded QP/NLP/MIP verdict with explicit global/local scope and
    /// optional incumbent, residual, bound, and gap evidence.
    OptimizationProgram(crate::mathematical_programming::ProgramSolution),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MathTruth {
    False,
    Unknown(Rc<str>),
    True,
}

impl MathTruth {
    pub fn not(self) -> Self {
        match self {
            Self::False => Self::True,
            Self::Unknown(reason) => Self::Unknown(reason),
            Self::True => Self::False,
        }
    }

    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::False, _) | (_, Self::False) => Self::False,
            (Self::True, Self::True) => Self::True,
            (Self::Unknown(left), Self::Unknown(right)) => {
                Self::Unknown(merge_unknown_reasons(&left, &right))
            }
            (Self::Unknown(reason), _) | (_, Self::Unknown(reason)) => Self::Unknown(reason),
        }
    }

    pub fn or(self, other: Self) -> Self {
        match (self, other) {
            (Self::True, _) | (_, Self::True) => Self::True,
            (Self::False, Self::False) => Self::False,
            (Self::Unknown(left), Self::Unknown(right)) => {
                Self::Unknown(merge_unknown_reasons(&left, &right))
            }
            (Self::Unknown(reason), _) | (_, Self::Unknown(reason)) => Self::Unknown(reason),
        }
    }

    pub fn xor(self, other: Self) -> Self {
        match (self, other) {
            (Self::Unknown(left), Self::Unknown(right)) => {
                Self::Unknown(merge_unknown_reasons(&left, &right))
            }
            (Self::Unknown(reason), _) | (_, Self::Unknown(reason)) => Self::Unknown(reason),
            (Self::True, Self::False) | (Self::False, Self::True) => Self::True,
            _ => Self::False,
        }
    }

    pub fn implies(self, other: Self) -> Self {
        self.not().or(other)
    }

    pub fn iff(self, other: Self) -> Self {
        self.clone().implies(other.clone()).and(other.implies(self))
    }
}

fn merge_unknown_reasons(left: &str, right: &str) -> Rc<str> {
    const MAX_ATOMS: usize = 15;
    const OMITTED: &str = "<additional reasons omitted>";
    let atoms = left
        .split(" | ")
        .chain(right.split(" | "))
        .filter(|reason| *reason != OMITTED)
        .collect::<std::collections::BTreeSet<_>>();
    let omitted = atoms.len() > MAX_ATOMS || left.contains(OMITTED) || right.contains(OMITTED);
    let mut reasons = atoms.iter().take(MAX_ATOMS).copied().collect::<Vec<_>>();
    if omitted {
        reasons.push(OMITTED);
    }
    Rc::from(reasons.join(" | "))
}

/// A callable defined by an equation (top-level `equation f(..):` or a local
/// `f(x) := ...`). Pure by construction (§5.28).
#[derive(Clone)]
pub struct FuncVal {
    pub params: Vec<String>,
    pub param_types: Vec<Option<sema_core::ast::Type>>,
    pub ret: Option<sema_core::ast::Type>,
    pub body: FuncBody,
    /// Only referenced lexical values are captured by local math functions.
    pub captures: Rc<std::collections::BTreeMap<String, MathValue>>,
    pub scope: Option<FuncScope>,
}

#[derive(Clone)]
pub enum FuncScope {
    /// Weak program-table ownership avoids sibling-equation cycles.
    Module(std::rc::Weak<std::cell::OnceCell<Rc<crate::eval::FuncTable>>>),
    /// Local snapshots share immutable tables; their original functions have
    /// no back-reference, so escaped callbacks retain siblings without cycles.
    Local {
        locals: Rc<crate::eval::FuncTable>,
        program: Rc<crate::eval::FuncTable>,
    },
}

impl FuncVal {
    pub fn scope_table(&self) -> Option<Rc<crate::eval::FuncTable>> {
        match self.scope.as_ref()? {
            FuncScope::Module(scope) => scope.upgrade()?.get().cloned(),
            FuncScope::Local { locals, program } => {
                let mut table = (**program).clone();
                table.extend(
                    locals
                        .iter()
                        .map(|(name, function)| (name.clone(), function.clone())),
                );
                Some(Rc::new(table))
            }
        }
    }
}

#[derive(Clone)]
pub enum FuncBody {
    /// `f(x) := <expr>`
    Expr(Rc<MathExpr>),
    /// `equation f(..): <items>`. Holds the shared `EquationDef` rather than a
    /// copy of its `body`, so registering an equation is a refcount bump
    /// instead of a deep clone of the whole body AST.
    Block(Rc<EquationDef>),
    /// A scientific unary kernel (`sin`, `sqrt`, …) lifted into a value by
    /// `∘`. Bare kernel names are not values anywhere else in the language —
    /// they are only callable — so composition is the sole constructor.
    Native {
        canonical: &'static str,
        kernel: fn(f64) -> f64,
    },
    /// `f ∘ g`: apply `inner` first, then feed its single result to `outer`
    /// (see `EvalCtx::eval_compose` for the full semantics). Both halves are
    /// shared, so building a composition never copies a body.
    Compose {
        outer: Rc<FuncVal>,
        inner: Rc<FuncVal>,
    },
}

#[derive(Debug, Clone)]
pub enum MathError {
    NotDifferentiable {
        at: String,
    },
    ShapeError {
        expected: String,
        got: String,
    },
    DTypeError {
        expected: String,
        got: String,
    },
    SingularMatrix {
        detail: String,
    },
    IllConditioned {
        condition: f64,
        residual: f64,
        detail: String,
    },
    NonSymmetric {
        max_asymmetry: f64,
    },
    NonFinite {
        what: String,
    },
    UnboundedDomain,
    UnknownUniverse,
    UnknownTruth,
    Diverged {
        residual: f64,
    },
    NotImplemented {
        atlas: String,
        symbol: String,
    },
    Undefined {
        name: String,
    },
    DomainError {
        msg: String,
    },
    ResourceLimit {
        msg: String,
    },
    /// A native-kernel backend failure (codegen, invalid
    /// `SEMA_KERNEL_BACKEND`) or a kernel-required equation outside the
    /// kernel fragment (LANGUAGE §5.28 "Native kernels").
    KernelError {
        msg: String,
    },
}

impl fmt::Display for MathError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MathError::NotDifferentiable { at } => write!(f, "NotDifferentiable: {at}"),
            MathError::ShapeError { expected, got } => {
                write!(f, "ShapeError: expected {expected}, got {got}")
            }
            MathError::DTypeError { expected, got } => {
                write!(f, "DTypeError: expected {expected}, got {got}")
            }
            MathError::SingularMatrix { detail } => write!(f, "SingularMatrix: {detail}"),
            MathError::IllConditioned {
                condition,
                residual,
                detail,
            } => write!(
                f,
                "IllConditioned: condition={condition:e}, residual={residual:e}: {detail}"
            ),
            MathError::NonSymmetric { max_asymmetry } => {
                write!(f, "NonSymmetric: maximum asymmetry {max_asymmetry:e}")
            }
            MathError::NonFinite { what } => write!(f, "NonFinite: {what}"),
            MathError::UnboundedDomain => write!(
                f,
                "UnboundedDomain: quantifier/aggregate needs a finite domain"
            ),
            MathError::UnknownUniverse => write!(
                f,
                "UnknownUniverse: indexed intersection of an empty family needs an explicit universe"
            ),
            MathError::UnknownTruth => write!(
                f,
                "UnknownTruth: an exact finite-set construction cannot decide an unknown predicate"
            ),
            MathError::Diverged { residual } => write!(f, "Diverged: residual {residual:.3e}"),
            MathError::NotImplemented { atlas, symbol } => {
                write!(f, "NotImplemented: {symbol} (atlas {atlas})")
            }
            MathError::Undefined { name } => write!(f, "Undefined: {name}"),
            MathError::DomainError { msg } => write!(f, "DomainError: {msg}"),
            MathError::ResourceLimit { msg } => write!(f, "ResourceLimit: {msg}"),
            MathError::KernelError { msg } => write!(f, "KernelError: {msg}"),
        }
    }
}

impl MathValue {
    /// Canonical exact-scalar constructor: integers on the `i64` fast path
    /// become `Int`; every other exact value stays an arbitrary-precision
    /// rational. All exact results must be built here so the `Int`/`Exact`
    /// split never produces two representations of one number.
    pub fn exact(value: BigRational) -> MathValue {
        if value.denom().is_one() {
            if let Some(integer) = value.numer().to_i64() {
                return MathValue::Int(integer);
            }
        }
        MathValue::Exact(value)
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            MathValue::Int(i) => Some(*i as f64),
            // Explicit exact→approx boundary: nearest f64, ±inf on overflow
            // (mirrors `Sym::eval` on `Sym::Exact` so both exact lanes agree).
            MathValue::Exact(q) => Some(crate::symbolic::rational_to_f64(q)),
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
            MathValue::Exact(value) => Some(value.clone()),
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
            MathValue::Exact(_) => "exact",
            MathValue::Num(_) => "num",
            MathValue::Complex(_) => "complex",
            MathValue::Bool(_) => "bool",
            MathValue::Truth(_) => "Truth",
            MathValue::Vector(_) => "vector",
            MathValue::Matrix { .. } => "matrix",
            MathValue::ComplexVector(_) => "complex vector",
            MathValue::ComplexMatrix { .. } => "complex matrix",
            MathValue::SparseMatrix(_) => "sparse matrix",
            MathValue::Set(_) => "set",
            MathValue::List(_) => "list",
            MathValue::Tuple(_) => "tuple",
            MathValue::Func(_) => "func",
            MathValue::Approx { .. } => "approx",
            MathValue::LinearProgram(_) => "LinearProgramResult",
            MathValue::OptimizationProgram(_) => "OptimizationResult",
            MathValue::Sym(_) => "sym",
            MathValue::Proof(_) => "proof",
        }
    }

    pub fn display(&self) -> String {
        match self {
            MathValue::Int(i) => i.to_string(),
            MathValue::Exact(q) => {
                if q.denom().is_one() {
                    q.numer().to_string()
                } else {
                    format!("{}/{}", q.numer(), q.denom())
                }
            }
            MathValue::Num(n) => fmt_num(*n),
            MathValue::Complex(value) => fmt_complex(*value),
            MathValue::Bool(b) => b.to_string(),
            MathValue::Truth(MathTruth::False) => "Truth.false".into(),
            MathValue::Truth(MathTruth::Unknown(reason)) => format!("Truth.unknown({reason:?})"),
            MathValue::Truth(MathTruth::True) => "Truth.true".into(),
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
            MathValue::ComplexVector(values) => {
                format!(
                    "[{}]",
                    values
                        .iter()
                        .map(|z| fmt_complex(*z))
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            }
            MathValue::ComplexMatrix { rows, cols, data } => {
                let mut lines = Vec::new();
                for r in 0..*rows {
                    let row: Vec<String> =
                        (0..*cols).map(|c| fmt_complex(data[r * cols + c])).collect();
                    lines.push(format!("[{}]", row.join(", ")));
                }
                format!("[{}]", lines.join(", "))
            }
            MathValue::SparseMatrix(matrix) => format!(
                "sparse[{}x{}](nnz={}, csr)",
                matrix.rows(),
                matrix.cols(),
                matrix.nnz()
            ),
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
                crate::proof::ProofResult::ProvedBezout { proof_ref, .. } => {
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
            MathValue::LinearProgram(result) => format!(
                "LinearProgramResult(status={}, solution={}, objective={}, primal_residual={}, iterations={}, method={})",
                result.status.as_str(),
                result
                    .solution
                    .as_ref()
                    .map(|values| MathValue::Vector(values.clone()).display())
                    .unwrap_or_else(|| "none".into()),
                result.objective.map(fmt_num).unwrap_or_else(|| "none".into()),
                result
                    .primal_residual
                    .map(fmt_num)
                    .unwrap_or_else(|| "none".into()),
                result.iterations,
                result.method,
            ),
            MathValue::OptimizationProgram(result) => format!(
                "OptimizationResult(status={}, solution={}, objective={}, primal_residual={}, optimality_residual={}, bound={}, relative_gap={}, iterations={}, nodes={}, method={}, scope={})",
                result.status.as_str(),
                result
                    .solution
                    .as_ref()
                    .map(|values| MathValue::Vector(values.clone()).display())
                    .unwrap_or_else(|| "none".into()),
                result.objective.map(fmt_num).unwrap_or_else(|| "none".into()),
                result
                    .primal_residual
                    .map(fmt_num)
                    .unwrap_or_else(|| "none".into()),
                result
                    .optimality_residual
                    .map(fmt_num)
                    .unwrap_or_else(|| "none".into()),
                result.bound.map(fmt_num).unwrap_or_else(|| "none".into()),
                result
                    .relative_gap
                    .map(fmt_num)
                    .unwrap_or_else(|| "none".into()),
                result.iterations,
                result.nodes,
                result.method,
                result.scope,
            ),
        }
    }

    /// Structural equality for set membership / `=` over concrete values.
    pub fn eq_val(&self, other: &MathValue) -> bool {
        match (self, other) {
            (MathValue::Int(a), MathValue::Int(b)) => a == b,
            (MathValue::Exact(a), MathValue::Exact(b)) => a == b,
            // Cross-representation exact equality. The canonical constructor
            // makes Exact==Int impossible, but equality stays total anyway.
            (MathValue::Exact(exact), MathValue::Int(integer))
            | (MathValue::Int(integer), MathValue::Exact(exact)) => {
                *exact == BigRational::from_integer(BigInt::from(*integer))
            }
            (MathValue::Exact(exact), MathValue::Num(float))
            | (MathValue::Num(float), MathValue::Exact(exact)) => {
                exact_float(*float).is_some_and(|value| value == *exact)
            }
            (MathValue::Num(a), MathValue::Num(b)) => a == b,
            (MathValue::Complex(a), MathValue::Complex(b)) => a == b,
            (MathValue::Int(integer), MathValue::Num(float))
            | (MathValue::Num(float), MathValue::Int(integer)) => exact_float(*float)
                .is_some_and(|value| value == BigRational::from_integer(BigInt::from(*integer))),
            (MathValue::Bool(a), MathValue::Bool(b)) => a == b,
            (MathValue::Truth(a), MathValue::Truth(b)) => a == b,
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
            (MathValue::ComplexVector(a), MathValue::ComplexVector(b)) => a == b,
            (
                MathValue::ComplexMatrix {
                    rows: ar,
                    cols: ac,
                    data: a,
                },
                MathValue::ComplexMatrix {
                    rows: br,
                    cols: bc,
                    data: b,
                },
            ) => ar == br && ac == bc && a == b,
            (MathValue::SparseMatrix(a), MathValue::SparseMatrix(b)) => a == b,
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
            (MathValue::LinearProgram(a), MathValue::LinearProgram(b)) => a == b,
            (MathValue::OptimizationProgram(a), MathValue::OptimizationProgram(b)) => a == b,
            _ => false,
        }
    }
}

fn scalar_comparison_rational(value: &MathValue) -> Option<BigRational> {
    match value {
        MathValue::Int(value) => Some(BigRational::from_integer(BigInt::from(*value))),
        MathValue::Exact(value) => Some(value.clone()),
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
        (crate::symbolic::Sym::Exact(exact), MathValue::Exact(value)) => Some(exact == value),
        (crate::symbolic::Sym::Approx(approx), MathValue::Exact(value)) => {
            exact_float(*approx).map(|rational| rational == *value)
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

/// Compact complex rendering matching the runtime spelling: `complex(re, im)`.
pub fn fmt_complex(z: Complex64) -> String {
    format!("complex({}, {})", fmt_num(z.real()), fmt_num(z.imag()))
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

// ---- exact literal lowering (LANGUAGE §5.28) ------------------------------
//
// Equation number literals are exact by construction: `MathKind::BigInt` and
// `MathKind::Decimal` carry canonical source text, and these constructors are
// the single place that text becomes a number. They are total: malformed text
// and resource-ceiling violations return typed errors, never a rounded float.

/// Maximum significant mantissa digits for an exact literal — the same source
/// bound the lexer enforces for integer literals (4,300 decimal digits).
pub(crate) const MAX_EXACT_LITERAL_DIGITS: usize = 4_300;

/// Largest base-10 up-scale a nonzero decimal literal may carry: a nonzero
/// mantissa times `10^k` has at least `k·log2(10)` bits, so any `k` above
/// `16_384·log10(2) ≈ 4_932` provably exceeds the component ceiling.
const MAX_EXACT_LITERAL_SCALE_UP: i64 =
    (crate::symbolic::MAX_EXACT_SCALAR_BITS as i64) * 30_103 / 100_000;

/// Largest base-10 down-scale: the reduced denominator of `n / 10^k` is at
/// least `10^k / n > 10^(k - 4_300)`, so any `k` above `4_300 + 4_933` leaves
/// a denominator provably past the ceiling for every admissible mantissa.
const MAX_EXACT_LITERAL_SCALE_DOWN: i64 = MAX_EXACT_LITERAL_DIGITS as i64 + 4_933;

fn literal_resource_error(text: &str, detail: String) -> MathError {
    MathError::ResourceLimit {
        msg: format!("exact literal `{text}` {detail}"),
    }
}

/// Parse the canonical decimal text of an oversized integer literal
/// (`MathKind::BigInt`) into an exact integer. The lexer already bounds the
/// source at 4,300 digits (≤ ~14,285 bits), which is strictly inside the
/// 16,384-bit runtime ceiling, so a digit-bounded literal never needs a
/// second bit check.
pub(crate) fn exact_integer_literal(text: &str) -> Result<BigInt, MathError> {
    let digits = text.strip_prefix('-').unwrap_or(text).len();
    if digits > MAX_EXACT_LITERAL_DIGITS {
        return Err(literal_resource_error(
            "<integer>",
            format!(
                "has {digits} digits, exceeding the {MAX_EXACT_LITERAL_DIGITS}-digit exact-integer limit"
            ),
        ));
    }
    text.parse::<BigInt>().map_err(|_| MathError::DomainError {
        msg: format!("malformed integer literal `{text}`"),
    })
}

/// Lower an exact decimal/scientific literal (`MathKind::Decimal`) to its
/// exact rational value: `0.1` → 1/10, `1.5e3` → 1500, `2.50` → 5/2.
pub(crate) fn exact_decimal_literal(text: &str) -> Result<BigRational, MathError> {
    let malformed = || MathError::DomainError {
        msg: format!("malformed decimal literal `{text}`"),
    };
    let (mantissa, exponent) = match text.find(['e', 'E']) {
        Some(position) => {
            let exponent_text = &text[position + 1..];
            let exponent = match exponent_text.parse::<i64>() {
                Ok(value) => value,
                Err(_) => {
                    let unsigned = exponent_text
                        .strip_prefix(['+', '-'])
                        .unwrap_or(exponent_text);
                    let digits_only =
                        !unsigned.is_empty() && unsigned.bytes().all(|b| b.is_ascii_digit());
                    return Err(if digits_only {
                        // A well-formed exponent too large for i64 is far past
                        // every scale ceiling: a resource error, not syntax.
                        literal_resource_error(
                            text,
                            "carries an exponent beyond the exact-scalar resource ceiling".into(),
                        )
                    } else {
                        malformed()
                    });
                }
            };
            (&text[..position], exponent)
        }
        None => (text, 0_i64),
    };
    let (negative, unsigned) = match mantissa.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, mantissa.strip_prefix('+').unwrap_or(mantissa)),
    };
    let (integer_part, fraction_part) = match unsigned.find('.') {
        Some(position) => (&unsigned[..position], &unsigned[position + 1..]),
        None => (unsigned, ""),
    };
    if integer_part.is_empty() && fraction_part.is_empty() {
        return Err(malformed());
    }
    if !integer_part
        .bytes()
        .chain(fraction_part.bytes())
        .all(|b| b.is_ascii_digit())
    {
        return Err(malformed());
    }
    let mut digits: String = integer_part
        .trim_start_matches('0')
        .chars()
        .chain(fraction_part.chars())
        .collect();
    if digits.bytes().all(|b| b == b'0') {
        return Ok(BigRational::zero());
    }
    // Fold trailing zeros of the mantissa into the scale so `1000e-9000`
    // style literals are judged by their reduced value, not their spelling.
    let mut scale = i64::try_from(fraction_part.len()).map_err(|_| malformed())?;
    while digits.ends_with('0') {
        digits.pop();
        scale -= 1;
    }
    if digits.trim_start_matches('0').len() > MAX_EXACT_LITERAL_DIGITS {
        return Err(literal_resource_error(
            text,
            format!(
                "has more than {MAX_EXACT_LITERAL_DIGITS} significant digits, exceeding the exact-literal limit"
            ),
        ));
    }
    let power = exponent.checked_sub(scale).ok_or_else(|| {
        literal_resource_error(
            text,
            "carries an exponent beyond the exact-scalar resource ceiling".into(),
        )
    })?;
    // Both literal ceilings fit u32, so the in-range check yields the exponent.
    let magnitude = u32::try_from(power.unsigned_abs())
        .ok()
        .filter(|_| (-MAX_EXACT_LITERAL_SCALE_DOWN..=MAX_EXACT_LITERAL_SCALE_UP).contains(&power))
        .ok_or_else(|| {
            literal_resource_error(
                text,
                format!(
                    "scales by 10^{power}, provably exceeding the {}-bit exact-scalar ceiling",
                    crate::symbolic::MAX_EXACT_SCALAR_BITS
                ),
            )
        })?;
    let mut numerator = digits.parse::<BigInt>().map_err(|_| malformed())?;
    if negative {
        numerator = -numerator;
    }
    let scale_factor = BigInt::from(10).pow(magnitude);
    let value = if power >= 0 {
        BigRational::from_integer(numerator * scale_factor)
    } else {
        BigRational::new(numerator, scale_factor)
    };
    crate::symbolic::validate_exact(&value, "decimal literal")?;
    Ok(value)
}
