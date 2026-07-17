//! The declarative native-module signature registry (LANGUAGE §5.32; release
//! contract §W3 "runtime dispatch is not sufficient language support").
//!
//! One authoritative const table describes every native `math.` member, the
//! exact-rational constructors (`QQ`/`Rational`/`rational`), the free
//! tensor/embedding builtins, and the equation-block differential operators.
//! Four consumers read it — nothing else may hand-list this surface:
//!
//! - the static checker (`typecheck.rs`): unknown-member / arity / keyword /
//!   literal-domain errors before running,
//! - `sema doc` (sema-cli): reflected native-module pages,
//! - the LSP (sema-lsp): `math.` completion items with signature + doc,
//! - the consistency tests (`tests/native_registry.rs`): every row dispatches
//!   at runtime, and every runtime dispatch-table entry has a row.
//!
//! The runtime dispatch tables in `prelude.rs` are const slices for exactly
//! that last reason: `runtime_math_dispatch_names` enumerates the REAL
//! dispatch surface, so the registry can never drift from it silently.

/// Namespace a native signature lives in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NativeModule {
    /// The `import math` stdlib namespace: `math.<name>`.
    Math,
    /// The governed external Lean adapter: `lean.<name>`.
    Lean,
    /// The bounded console LaTeX renderer: `latex.<name>`.
    Latex,
    /// Governed persistent-worker Python bridge: `python.<name>`.
    Python,
    /// Ambient free builtin (no import): `<name>(...)`.
    Builtin,
    /// Equation-block construct (`equation:` items): `<name>(...)` inside the
    /// math sublanguage only — never ordinary runtime call dispatch.
    Equation,
}

impl NativeModule {
    /// Source prefix a caller writes before the member name.
    pub fn prefix(self) -> &'static str {
        match self {
            NativeModule::Math => "math.",
            NativeModule::Lean => "lean.",
            NativeModule::Latex => "latex.",
            NativeModule::Python => "python.",
            NativeModule::Builtin | NativeModule::Equation => "",
        }
    }

    /// Stable label for docs/reports.
    pub fn label(self) -> &'static str {
        match self {
            NativeModule::Math => "math",
            NativeModule::Lean => "lean",
            NativeModule::Latex => "latex",
            NativeModule::Python => "python",
            NativeModule::Builtin => "builtins",
            NativeModule::Equation => "equation",
        }
    }
}

/// What kind of member a row describes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemberKind {
    Function,
    /// Resolved at attribute time (`math.pi`); calling it is a static error.
    Constant,
}

/// Where the row is callable today. There is deliberately no "planned" state:
/// a row exists only when the implementation dispatches it (fail closed).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Availability {
    /// Ordinary runtime dispatch (tree-walker and VM fallback path).
    Runtime,
    /// Equation engine only: valid inside `equation` items, not `math.<name>`.
    EquationOnly,
}

/// Positional-arity contract. `max: None` means variadic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Arity {
    pub min: usize,
    pub max: Option<usize>,
}

/// Keyword-argument policy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeywordPolicy {
    /// Any keyword argument is a `TypeError` at runtime (and statically).
    Rejected,
    /// Only the listed keywords are accepted.
    Only(&'static [&'static str]),
    /// Arbitrary keyword names are forwarded to the foreign callable.
    Any,
}

/// Domain of one positional argument slot, as the static checker reasons
/// about literals. The human-readable `domain` string on the row carries the
/// precise mathematical condition (for docs/LSP).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ArgDomain {
    /// Scalar number: `int`, `rational`, or `float`.
    Number,
    /// Scalar number, or `Tensor`/`Embedding` mapped elementwise.
    NumberOrTensor,
    /// Equation scalar, symbolic expression, or recursively numeric
    /// list/tuple/Tensor; rounded elementwise while preserving its container.
    Roundable,
    /// Exact `int` (i64 fast path) only.
    Int,
    /// `Tensor`/`Embedding`, nested numeric list/tuple, or a numeric scalar
    /// (coerced to rank 0).
    TensorLike,
    /// Tensor shape: a nonnegative exact integer or a list/tuple of them.
    Shape,
    /// Iterable of numbers: list, tuple, `Tensor`, or `Embedding`.
    NumericIterable,
    /// Iterable of finite real or complex numbers.
    ComplexNumericIterable,
    /// Exact-integer list/tuple; floating tensor lanes cannot preserve this domain.
    ExactIntIterable,
    /// Text.
    Text,
    /// Text without runtime display coercion.
    StrictText,
    /// A concrete list value (not a scalar silently treated as an empty list).
    List,
    /// A callable equation/function reference.
    Callable,
    /// Explicit immutable bounded mathematical set.
    FiniteSet,
    /// Iterable whose members must each be a FiniteSet.
    FiniteSetFamily,
    /// Strict boolean or explicit three-valued Truth.
    TruthOrBool,
    /// Finite nonempty rank-2 dense-real matrix literal/value.
    DenseRealMatrix,
    /// Finite nonempty rank-2 dense real or complex matrix; a literal can
    /// only ever be real (equations have no complex literals).
    DenseMatrix,
    /// Canonical CSR sparse matrix built by `sparse(...)`; list/tuple
    /// literals are never sparse.
    SparseMatrix,
    /// Any value; never statically checked.
    Any,
}

#[cfg(test)]
const NUMBER_THEORY_EQUATION_NAMES: &[&str] = &[
    "chinese_remainder",
    "crt",
    "divisor_count",
    "divisors",
    "factorint",
    "is_prime",
    "mobius",
    "mod_inverse",
    "next_prime",
    "prev_prime",
    "prime",
    "prime_count",
    "prime_nth",
    "primepi",
    "totient",
];

#[cfg(test)]
const INTERPOLATION_EQUATION_NAMES: &[&str] = &["interpolate", "polynomial_interpolate"];

#[cfg(test)]
const STATISTICS_EQUATION_NAMES: &[&str] = &[
    "Corr",
    "Cov",
    "D_KL",
    "E",
    "H",
    "JS",
    "Var",
    "correlation",
    "covariance",
    "cross_entropy",
    "entropy",
    "expectation",
    "js_divergence",
    "kl_divergence",
    "mean",
    "std",
    "variance",
];

#[cfg(test)]
const ROUNDING_EQUATION_NAMES: &[&str] = &["ceil", "floor", "fract", "round", "trunc"];

impl ArgDomain {
    /// Short docs label.
    pub fn label(self) -> &'static str {
        match self {
            ArgDomain::Number => "number",
            ArgDomain::NumberOrTensor => "number | Tensor",
            ArgDomain::Roundable => "number | symbolic | numeric container",
            ArgDomain::Int => "int",
            ArgDomain::TensorLike => "Tensor | list | number",
            ArgDomain::Shape => "int | list[int]",
            ArgDomain::NumericIterable => "iterable[number]",
            ArgDomain::ComplexNumericIterable => "iterable[number | complex]",
            ArgDomain::ExactIntIterable => "list[int] | tuple[int]",
            ArgDomain::Text => "str",
            ArgDomain::StrictText => "str",
            ArgDomain::List => "list",
            ArgDomain::Callable => "callable",
            ArgDomain::FiniteSet => "FiniteSet",
            ArgDomain::FiniteSetFamily => "iterable[FiniteSet]",
            ArgDomain::TruthOrBool => "bool | Truth",
            ArgDomain::DenseRealMatrix => "Matrix[float]",
            ArgDomain::DenseMatrix => "Matrix[float | complex]",
            ArgDomain::SparseMatrix => "SparseMatrix",
            ArgDomain::Any => "any",
        }
    }
}

/// Return/evidence type of a row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReturnKind {
    /// Dynamically typed foreign/runtime value.
    Any,
    /// Scalar boolean.
    Bool,
    /// Scalar `float`.
    Float,
    /// Checked exact integer (`int`, promoting to BigInt where implemented).
    ExactInt,
    /// Exact rational (`QQ`) in canonical coprime/positive-denominator form.
    Rational,
    /// Scalar `float` for scalar input; same-shape `Tensor` for tensor input.
    MatchInput,
    /// Checked exact integer for scalar input; elementwise f64 `Tensor` for
    /// tensor input.
    IntOrTensor,
    /// Equation rounding result: exact scalar, float, symbolic/evidence value,
    /// or a shape-preserving numeric container.
    Rounded,
    /// Exactness-following number: `int`/`rational` stay exact, any `float`
    /// input makes the result `float`.
    Number,
    /// Exactness-following scalar for ordinary iterables; `Tensor` for an
    /// axis-preserving tensor reduction.
    NumberOrTensor,
    /// A `Tensor`.
    Tensor,
    /// Scalar `bool` for whole-tensor reductions; boolean `Tensor` with axis.
    BoolOrTensor,
    /// A runtime string.
    Text,
    /// `list[int]`.
    IntList,
    /// Exact prime factorization as `(prime, exponent)` pairs.
    Factorization,
    /// `list[float]`.
    FloatList,
    /// `list[int | rational | float]` following operand exactness per entry.
    NumberList,
    /// Equation-engine vector value.
    Vector,
    /// Equation-engine scalar or vector, following the differentiated target.
    ScalarOrVector,
    /// Equation-engine matrix value.
    Matrix,
    /// Two-matrix factorization result, such as `(Q, R)`.
    MatrixPair,
    /// Symmetric eigendecomposition result `(eigenvalues, eigenvectors)`.
    SymmetricEigenPair,
    /// Reduced SVD result `(U, singular_values, Vt)`.
    SvdTriple,
    /// Least-squares result `(solution, residual_norm, rank, singular_values)`.
    LeastSquares,
    /// Equation-engine scalar following operand dtype (real or complex).
    ComplexAwareScalar,
    /// Equation-engine vector following operand dtype: real in, `Vec`; any
    /// complex operand, complex `Vec`.
    ComplexAwareVector,
    /// Equation-engine matrix following operand dtype (real or complex).
    ComplexAwareMatrix,
    /// Two-matrix factorization following operand dtype (real or complex).
    ComplexAwareMatrixPair,
    /// LU result following operand dtype: `(L, U, permutation)`.
    ComplexAwareLu,
    /// Hermitian/symmetric eigen result with real eigenvalues and real or
    /// complex eigenvectors.
    ComplexAwareEigenPair,
    /// Reduced SVD with real singular values and real or complex factors.
    ComplexAwareSvdTriple,
    /// Least-squares result with a real or complex solution.
    ComplexAwareLeastSquares,
    /// Sparse product result: `Vec` for a vector operand, `Matrix` for a
    /// dense-matrix operand.
    VectorOrMatrix,
    /// Canonical CSR sparse matrix; exits equations as a tagged record.
    SparseMatrixRecord,
    /// Sparse-preserving product, or dense contraction following the operand.
    SparseProduct,
    /// `(L, U, permutation)` sparse LU factors.
    SparseLu,
    /// `(eigenvalue, eigenvector, residual, iterations, converged)`.
    SparseEigen,
    /// Conditional symbolic result `(expression, side_conditions)`.
    SymbolicConditional,
    /// Explicit ODE result `(Approx[Vec], accepted_steps, rejected_steps)`.
    OdeSolution,
    /// Bounded LP verdict with optional incumbent fields and solver evidence.
    LinearProgram,
    /// Two-element tuple `(quotient, remainder)` following operand exactness.
    NumberPair,
    /// Two exact integers, such as `(solution, combined_modulus)`.
    ExactIntPair,
    /// Structured checked proof result with replayable evidence or `Unknown`.
    Proof,
    /// Bounded external Lean kernel-check result.
    LeanCheck,
    /// A named public scientific scalar domain.
    Domain(&'static str),
    /// Immutable bounded mathematical set.
    FiniteSet,
    /// Explicit three-valued truth.
    Truth,
}

impl ReturnKind {
    /// Type token used in rendered signatures.
    pub fn display(self) -> &'static str {
        match self {
            ReturnKind::Any => "any",
            ReturnKind::Bool => "bool",
            ReturnKind::Float => "float",
            ReturnKind::ExactInt => "int",
            ReturnKind::Rational => "rational",
            ReturnKind::MatchInput => "float | Tensor",
            ReturnKind::IntOrTensor => "int | Tensor",
            ReturnKind::Rounded => "int | rational | float | list | tuple | Tensor | Sym | Approx",
            ReturnKind::Number => "int | rational | float",
            ReturnKind::NumberOrTensor => "int | rational | float | Tensor",
            ReturnKind::Tensor => "Tensor",
            ReturnKind::BoolOrTensor => "bool | Tensor",
            ReturnKind::Text => "str",
            ReturnKind::IntList => "list[int]",
            ReturnKind::Factorization => "list[tuple[int, int]]",
            ReturnKind::FloatList => "list[float]",
            ReturnKind::NumberList => "list[int | rational | float]",
            ReturnKind::Vector => "Vec",
            ReturnKind::ScalarOrVector => "float | Vec",
            ReturnKind::Matrix => "Matrix",
            ReturnKind::MatrixPair => "tuple[Matrix, Matrix]",
            ReturnKind::SymmetricEigenPair => "tuple[Vec, Matrix]",
            ReturnKind::SvdTriple => "tuple[Matrix, Vec, Matrix]",
            ReturnKind::LeastSquares => "tuple[Vec, float, int, Vec]",
            ReturnKind::ComplexAwareScalar => "float | complex",
            ReturnKind::ComplexAwareVector => "Vec[float | complex]",
            ReturnKind::ComplexAwareMatrix => "Matrix[float | complex]",
            ReturnKind::ComplexAwareMatrixPair => {
                "tuple[Matrix[float | complex], Matrix[float | complex]]"
            }
            ReturnKind::ComplexAwareLu => {
                "tuple[Matrix[float | complex], Matrix[float | complex], list[int]]"
            }
            ReturnKind::ComplexAwareEigenPair => "tuple[Vec[float], Matrix[float | complex]]",
            ReturnKind::ComplexAwareSvdTriple => {
                "tuple[Matrix[float | complex], Vec[float], Matrix[float | complex]]"
            }
            ReturnKind::ComplexAwareLeastSquares => {
                "tuple[Vec[float | complex], float, int, Vec[float]]"
            }
            ReturnKind::VectorOrMatrix => "Vec | Matrix",
            ReturnKind::SparseMatrixRecord => "SparseMatrix",
            ReturnKind::SparseProduct => "SparseMatrix | Vec | Matrix",
            ReturnKind::SparseLu => "tuple[SparseMatrix, SparseMatrix, list[int]]",
            ReturnKind::SparseEigen => "tuple[float, Vec, float, int, bool]",
            ReturnKind::SymbolicConditional => "tuple[Sym, list[Sym]]",
            ReturnKind::OdeSolution => "tuple[Approx[Vec], int, int]",
            ReturnKind::LinearProgram => "LinearProgramResult",
            ReturnKind::NumberPair => "tuple[int | rational | float, int | rational | float]",
            ReturnKind::ExactIntPair => "tuple[int, int]",
            ReturnKind::Proof => "ProofResult",
            ReturnKind::LeanCheck => "LeanCheckResult",
            ReturnKind::Domain(name) => name,
            ReturnKind::FiniteSet => "FiniteSet",
            ReturnKind::Truth => "Truth",
        }
    }
}

/// Shape/broadcast behavior of a row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ShapeBehavior {
    /// Scalar arguments and a scalar result only.
    ScalarOnly,
    /// Unary map over scalars or every element of a `Tensor`/`Embedding`,
    /// preserving shape.
    Elementwise,
    /// Binary map using NumPy-compatible trailing-axis broadcasting, with a
    /// typed `ShapeError` for incompatible dimensions.
    ElementwiseBinary,
    /// Collapses an iterable/tensor to a scalar.
    Reduction,
    /// Builds a new tensor/embedding/rational value.
    Constructor,
    /// Shape-transforming contraction (matrix product).
    Contraction,
    /// Matrix decomposition or inverse with shape-dependent structured output.
    Decomposition,
    /// Reads metadata without mapping values.
    Introspection,
    /// Differential operator over free scalar variables (equation engine).
    Differential,
    /// Bounded explicit time evolution with solver evidence.
    TimeEvolution,
    /// Bounded optimization problem with status and residual evidence.
    Optimization,
    /// Finite signal/image transform with shape and normalization metadata.
    Transform,
    /// Symbolic transform preserving explicit domain conditions.
    Symbolic,
    /// Exact bounded finite-set/logic operation.
    SetLogic,
}

impl ShapeBehavior {
    /// Short docs label.
    pub fn label(self) -> &'static str {
        match self {
            ShapeBehavior::ScalarOnly => "scalar",
            ShapeBehavior::Elementwise => "elementwise",
            ShapeBehavior::ElementwiseBinary => "elementwise (binary broadcast)",
            ShapeBehavior::Reduction => "reduction",
            ShapeBehavior::Constructor => "constructor",
            ShapeBehavior::Contraction => "contraction",
            ShapeBehavior::Decomposition => "decomposition",
            ShapeBehavior::Introspection => "introspection",
            ShapeBehavior::Differential => "differential",
            ShapeBehavior::TimeEvolution => "time evolution",
            ShapeBehavior::Optimization => "optimization",
            ShapeBehavior::Transform => "transform",
            ShapeBehavior::Symbolic => "symbolic",
            ShapeBehavior::SetLogic => "finite set / three-valued logic",
        }
    }
}

/// One native signature row. `example` is the canonical dispatch-proving call:
/// the consistency test executes it in a scratch session, so it must evaluate
/// successfully with `import math` and the row's `effects` granted.
#[derive(Debug)]
pub struct NativeSignature {
    pub module: NativeModule,
    pub name: &'static str,
    pub kind: MemberKind,
    pub availability: Availability,
    /// Dispatch/report family: "unary" | "binary" | "integer" | "rounding" |
    /// "tensor" | "reduction" | "constant" | "rational" | "embedding" |
    /// "equation".
    pub family: &'static str,
    pub arity: Arity,
    pub params: &'static [(&'static str, ArgDomain)],
    pub keywords: KeywordPolicy,
    /// One-line input-domain condition (human-readable, exact).
    pub domain: &'static str,
    pub returns: ReturnKind,
    pub shape: ShapeBehavior,
    /// Effect row entries the call needs (empty = pure).
    pub effects: &'static [&'static str],
    /// Canonical valid call (or constant read) proving runtime dispatch.
    pub example: &'static str,
    /// One-line doc.
    pub doc: &'static str,
}

impl NativeSignature {
    /// `math.atan2` / `QQ` / `jacobian`.
    pub fn qualified_name(&self) -> String {
        format!("{}{}", self.module.prefix(), self.name)
    }

    /// Rendered signature: `math.atan2(y, x) -> float`, `math.pi: float`,
    /// `math.gcd(values...) -> int`, `math.log(x, base?) -> float | Tensor`.
    pub fn signature(&self) -> String {
        let qualified = self.qualified_name();
        match self.kind {
            MemberKind::Constant => format!("{qualified}: {}", self.returns.display()),
            MemberKind::Function => {
                let mut rendered = Vec::with_capacity(self.params.len());
                for (index, (param, _)) in self.params.iter().enumerate() {
                    let variadic = self.arity.max.is_none() && index + 1 == self.params.len();
                    let optional = !variadic && index >= self.arity.min;
                    rendered.push(if variadic {
                        format!("{param}...")
                    } else if optional {
                        format!("{param}?")
                    } else {
                        (*param).to_string()
                    });
                }
                format!(
                    "{qualified}({}) -> {}",
                    rendered.join(", "),
                    self.returns.display()
                )
            }
        }
    }

    /// Arity wording matching the runtime's own error messages.
    pub fn arity_phrase(&self) -> String {
        match (self.arity.min, self.arity.max) {
            (min, Some(max)) if min == max => match min {
                0 => "no arguments".to_string(),
                1 => "exactly one argument".to_string(),
                2 => "exactly two arguments".to_string(),
                n => format!("exactly {n} arguments"),
            },
            (1, Some(2)) => "one or two arguments".to_string(),
            (min, Some(max)) => format!("{min} to {max} arguments"),
            (0, None) => "any number of arguments".to_string(),
            (min, None) => format!("at least {min} argument(s)"),
        }
    }

    /// Whether `count` positional arguments satisfy the arity contract.
    pub fn accepts_positional(&self, count: usize) -> bool {
        count >= self.arity.min && self.arity.max.map(|max| count <= max).unwrap_or(true)
    }

    /// Whether keyword `name` is accepted.
    pub fn accepts_keyword(&self, name: &str) -> bool {
        match self.keywords {
            KeywordPolicy::Rejected => false,
            KeywordPolicy::Only(allowed) => allowed.contains(&name),
            KeywordPolicy::Any => true,
        }
    }

    /// The declared domain for positional slot `index` (variadic tail slots
    /// reuse the last declared parameter domain).
    pub fn param_domain(&self, index: usize) -> ArgDomain {
        match self.params.get(index) {
            Some((_, domain)) => *domain,
            None if self.arity.max.is_none() => self
                .params
                .last()
                .map(|(_, domain)| *domain)
                .unwrap_or(ArgDomain::Any),
            None => ArgDomain::Any,
        }
    }
}

const NUMBER_OR_TENSOR_X: &[(&str, ArgDomain)] = &[("x", ArgDomain::NumberOrTensor)];

/// The authoritative table. Ordering: math unary, `log`, math binary, checked
/// integer, integer rounding, math tensor forwards, math constants, rational
/// constructors, free tensor/embedding builtins, Lean adapter, equation operators.
pub const NATIVE_SIGNATURES: &[NativeSignature] = &[
    // ---- math: unary elementwise (float kernels; finite-in/finite-out) ----
    unary("cos", "finite real x (radians)", "math.cos(0.5)", "Cosine of x."),
    unary("sin", "finite real x (radians)", "math.sin(0.5)", "Sine of x."),
    unary("tan", "finite real x (radians)", "math.tan(0.5)", "Tangent of x."),
    unary("acos", "x in [-1, 1]", "math.acos(0.5)", "Arc cosine, in radians."),
    unary("asin", "x in [-1, 1]", "math.asin(0.5)", "Arc sine, in radians."),
    unary("atan", "finite real x", "math.atan(0.5)", "Arc tangent, in radians."),
    unary(
        "cosh",
        "finite real x; result must stay finite",
        "math.cosh(0.5)",
        "Hyperbolic cosine.",
    ),
    unary(
        "sinh",
        "finite real x; result must stay finite",
        "math.sinh(0.5)",
        "Hyperbolic sine.",
    ),
    unary("tanh", "finite real x", "math.tanh(0.5)", "Hyperbolic tangent."),
    unary("acosh", "x >= 1", "math.acosh(1.5)", "Inverse hyperbolic cosine."),
    unary("asinh", "finite real x", "math.asinh(0.5)", "Inverse hyperbolic sine."),
    unary("atanh", "x in (-1, 1)", "math.atanh(0.5)", "Inverse hyperbolic tangent."),
    unary(
        "exp",
        "finite real x; result must stay finite",
        "math.exp(1.0)",
        "e raised to x.",
    ),
    unary(
        "exp2",
        "finite real x; result must stay finite",
        "math.exp2(3.0)",
        "2 raised to x.",
    ),
    unary(
        "expm1",
        "finite real x; result must stay finite",
        "math.expm1(0.5)",
        "exp(x) - 1, accurate near zero.",
    ),
    unary("ln", "x > 0", "math.ln(2.0)", "Natural logarithm."),
    unary("log2", "x > 0", "math.log2(8.0)", "Base-2 logarithm."),
    unary("log10", "x > 0", "math.log10(100.0)", "Base-10 logarithm."),
    unary("log1p", "x > -1", "math.log1p(0.5)", "ln(1 + x), accurate near zero."),
    unary("sqrt", "x >= 0", "math.sqrt(2.0)", "Square root."),
    unary(
        "cbrt",
        "finite real x",
        "math.cbrt(-8.0)",
        "Cube root (defined for negative x).",
    ),
    unary("abs", "finite real x", "math.abs(-2.5)", "Absolute value (float kernel)."),
    unary(
        "fabs",
        "finite real x",
        "math.fabs(-2.5)",
        "Absolute value (float kernel; alias of abs).",
    ),
    unary("fract", "finite real x", "math.fract(2.75)", "Fractional part (x - trunc(x))."),
    unary("degrees", "finite real x (radians)", "math.degrees(1.0)", "Radians to degrees."),
    unary(
        "rad2deg",
        "finite real x (radians)",
        "math.rad2deg(1.0)",
        "Radians to degrees (alias of degrees).",
    ),
    unary("radians", "finite real x (degrees)", "math.radians(180.0)", "Degrees to radians."),
    unary(
        "deg2rad",
        "finite real x (degrees)",
        "math.deg2rad(180.0)",
        "Degrees to radians (alias of radians).",
    ),
    unary("recip", "x != 0", "math.recip(4.0)", "Reciprocal 1/x."),
    unary(
        "sign",
        "finite real x",
        "math.sign(-3.5)",
        "Sign of x as -1.0, 0.0 (signed zero), or 1.0.",
    ),
    unary("sgn", "finite real x", "math.sgn(-3.5)", "Sign of x (alias of sign)."),
    unary("erf", "finite real x", "math.erf(0.5)", "Gauss error function."),
    unary(
        "erfc",
        "finite real x",
        "math.erfc(0.5)",
        "Complementary error function 1 - erf(x).",
    ),
    unary(
        "gamma",
        "finite real x, not a nonpositive integer; result must stay finite",
        "math.gamma(4.5)",
        "Gamma function Γ(x).",
    ),
    unary(
        "lgamma",
        "finite real x, not a nonpositive integer",
        "math.lgamma(4.5)",
        "Natural log of |Γ(x)|.",
    ),
    // `log` is both unary (natural log) and binary (explicit base).
    NativeSignature {
        module: NativeModule::Math,
        name: "log",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "unary",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("x", ArgDomain::NumberOrTensor), ("base", ArgDomain::NumberOrTensor)],
        keywords: KeywordPolicy::Rejected,
        domain: "x > 0; base > 0 and base != 1 when given",
        returns: ReturnKind::MatchInput,
        shape: ShapeBehavior::Elementwise,
        effects: &[],
        example: "math.log(81.0, 3.0)",
        doc: "Natural logarithm, or the base-`base` logarithm with two arguments.",
    },
    // ---- math: binary elementwise (NumPy trailing-axis broadcast) ----
    binary(
        "atan2",
        &[("y", ArgDomain::NumberOrTensor), ("x", ArgDomain::NumberOrTensor)],
        "finite reals (signed zeros respected)",
        "math.atan2(0.75, -0.25)",
        "Arc tangent of y/x using both signs to pick the quadrant.",
    ),
    binary(
        "hypot",
        &[("x", ArgDomain::NumberOrTensor), ("y", ArgDomain::NumberOrTensor)],
        "finite reals; result must stay finite",
        "math.hypot(3.0, 4.0)",
        "Euclidean norm sqrt(x² + y²) without intermediate overflow.",
    ),
    binary(
        "copysign",
        &[("magnitude", ArgDomain::NumberOrTensor), ("sign", ArgDomain::NumberOrTensor)],
        "finite reals",
        "math.copysign(3.0, -0.0)",
        "Magnitude of the first argument with the sign of the second.",
    ),
    binary(
        "pow",
        &[("base", ArgDomain::NumberOrTensor), ("exponent", ArgDomain::NumberOrTensor)],
        "finite reals; negative base needs an integral exponent; result must stay finite",
        "math.pow(2.0, 10.5)",
        "base raised to exponent (float power).",
    ),
    binary(
        "fmod",
        &[("x", ArgDomain::NumberOrTensor), ("y", ArgDomain::NumberOrTensor)],
        "finite reals, y != 0",
        "math.fmod(-7.5, 2.0)",
        "C-style remainder with the sign of x.",
    ),
    binary(
        "remainder",
        &[("x", ArgDomain::NumberOrTensor), ("y", ArgDomain::NumberOrTensor)],
        "finite reals, y != 0",
        "math.remainder(7.0, 2.0)",
        "IEEE 754 remainder (nearest-multiple, ties to even).",
    ),
    binary(
        "nextafter",
        &[("x", ArgDomain::NumberOrTensor), ("toward", ArgDomain::NumberOrTensor)],
        "finite reals",
        "math.nextafter(1.0, 2.0)",
        "Next representable f64 after x toward the second argument.",
    ),
    // ---- math: checked-i64 integer family (loud domain/overflow errors) ----
    NativeSignature {
        module: NativeModule::Math,
        name: "factorial",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "integer",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params: &[("n", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "int 0 <= n <= 20 (i64 result)",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "math.factorial(12)",
        doc: "n! with checked i64 overflow.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "comb",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "integer",
        arity: Arity {
            min: 2,
            max: Some(2),
        },
        params: &[("n", ArgDomain::Int), ("k", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "ints n >= 0, k >= 0 (0 when k > n)",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "math.comb(10, 3)",
        doc: "Binomial coefficient C(n, k) with checked i64 overflow.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "perm",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "integer",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("n", ArgDomain::Int), ("k", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "ints n >= 0, k >= 0 (k defaults to n; 0 when k > n)",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "math.perm(10, 3)",
        doc: "Partial permutations P(n, k) with checked i64 overflow.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "gcd",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "integer",
        arity: Arity { min: 0, max: None },
        params: &[("values", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "any i64 ints (absolute values; 0 with no arguments)",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "math.gcd(12, 18, 30)",
        doc: "Greatest common divisor of the arguments.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "lcm",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "integer",
        arity: Arity { min: 0, max: None },
        params: &[("values", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "any i64 ints (0 if any argument is 0); checked overflow",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "math.lcm(4, 6)",
        doc: "Least common multiple of the arguments with checked i64 overflow.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "isqrt",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "integer",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params: &[("n", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "int n >= 0",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "math.isqrt(17)",
        doc: "Integer square root: floor of the exact square root.",
    },
    // ---- math: integer rounding (exact scalars; f64 tensors) ----
    rounding("floor", "math.floor(2.75)", "Largest integer <= x."),
    rounding("ceil", "math.ceil(2.25)", "Smallest integer >= x."),
    rounding("trunc", "math.trunc(-2.75)", "Integer part of x (toward zero)."),
    rounding("round", "math.round(2.5)", "Nearest integer, ties to even."),
    // ---- math: tensor/embedding ops forwarded to the free builtins ----
    NativeSignature {
        module: NativeModule::Math,
        name: "tensor",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("data", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["dtype"]),
        domain: "uniform nested numeric or bool data with optional matching f64/bool dtype; bounded rank/elements",
        returns: ReturnKind::Tensor,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "math.tensor([1.0, 2.0], dtype=\"f64\")",
        doc: "Build a typed Tensor from rectangular nested data.",
    },
    tensor_op(
        NativeModule::Math,
        "matmul",
        &[("a", ArgDomain::TensorLike), ("b", ArgDomain::TensorLike)],
        Arity { min: 2, max: Some(2) },
        "2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise",
        ReturnKind::Tensor,
        ShapeBehavior::Contraction,
        "math.matmul(math.eye(2), math.ones([2, 2]))",
        "Matrix product (or matrix·vector), shape-checked.",
    ),
    tensor_op(
        NativeModule::Math,
        "dot",
        &[("a", ArgDomain::TensorLike), ("b", ArgDomain::TensorLike)],
        Arity { min: 2, max: Some(2) },
        "two equal-length 1-D vectors (bounded reduction work)",
        ReturnKind::Float,
        ShapeBehavior::Reduction,
        "math.dot(math.tensor([1.0, 2.0]), math.tensor([3.0, 4.0]))",
        "Dot product of two vectors.",
    ),
    tensor_op(
        NativeModule::Math,
        "zeros",
        &[("shape", ArgDomain::Shape)],
        Arity { min: 1, max: Some(1) },
        "nonnegative exact int or list/tuple of them (bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "math.zeros([2, 3])",
        "Tensor of zeros with the given shape.",
    ),
    tensor_op(
        NativeModule::Math,
        "ones",
        &[("shape", ArgDomain::Shape)],
        Arity { min: 1, max: Some(1) },
        "nonnegative exact int or list/tuple of them (bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "math.ones(3)",
        "Tensor of ones with the given shape.",
    ),
    tensor_op(
        NativeModule::Math,
        "eye",
        &[("n", ArgDomain::Shape)],
        Arity { min: 1, max: Some(1) },
        "one nonnegative exact int dimension (bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "math.eye(2)",
        "n×n identity matrix.",
    ),
    tensor_op(
        NativeModule::Math,
        "arange",
        &[("stop", ArgDomain::Int)],
        Arity { min: 1, max: Some(1) },
        "exact integer stop (negative yields an empty tensor; bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "math.arange(4)",
        "1-D tensor of 0.0..stop-1.",
    ),
    NativeSignature {
        module: NativeModule::Math,
        name: "mean",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("values", ArgDomain::NumericIterable)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "non-empty iterable, or finite f64/complex tensor with optional integer axis/keepdims",
        returns: ReturnKind::NumberOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "math.mean([1.0, 2.0, 4.0])",
        doc: "Mean; exact rational for exact inputs, float once any float enters, or deterministic complex tensor reduction.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "sum",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("values", ArgDomain::NumericIterable), ("start", ArgDomain::Number)],
        keywords: KeywordPolicy::Only(&["start", "axis", "keepdims"]),
        domain: "iterable plus optional start, or finite f64/complex tensor with optional integer axis/keepdims",
        returns: ReturnKind::NumberOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "math.sum([1, 2, 3], start=4)",
        doc: "Sum; exact for exact inputs, float once any float enters, or deterministic complex tensor reduction.",
    },
    // ---- math: constants (attribute reads, not calls) ----
    constant("pi", "math.pi", "The circle constant π."),
    constant("e", "math.e", "Euler's number e."),
    constant("tau", "math.tau", "The circle constant τ = 2π."),
    constant("inf", "math.inf", "Positive infinity (f64)."),
    constant("nan", "math.nan", "Quiet NaN (f64)."),
    // ---- free builtins: exact rational constructors ----
    rational_ctor("QQ", "QQ(1, 3)"),
    rational_ctor("Rational", "Rational(2, 4)"),
    rational_ctor("rational", "rational(0.5)"),
    finite_builtin("FiniteSet", Arity { min: 0, max: None }, &[("items", ArgDomain::Any)], ReturnKind::FiniteSet, "FiniteSet(1, 2, 2)", "Construct a canonical finite set from explicit elements."),
    finite_builtin("set", Arity { min: 0, max: Some(1) }, &[("iterable", ArgDomain::Any)], ReturnKind::FiniteSet, "set([1, 2, 2])", "Explicitly convert a list, tuple, or FiniteSet to FiniteSet."),
    finite_builtin("subset", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::Bool, "subset({1}, {1, 2})", "Test extensional subset."),
    finite_builtin("proper_subset", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::Bool, "proper_subset({1}, {1, 2})", "Test strict extensional subset."),
    finite_builtin("superset", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::Bool, "superset({1, 2}, {1})", "Test extensional superset."),
    finite_builtin("union", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::FiniteSet, "union({1}, {2})", "Bounded finite-set union."),
    finite_builtin("intersection", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::FiniteSet, "intersection({1, 2}, {2, 3})", "Bounded finite-set intersection."),
    finite_builtin("set_difference", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::FiniteSet, "set_difference({1, 2}, {2})", "Bounded finite-set difference."),
    finite_builtin("symmetric_difference", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::FiniteSet, "symmetric_difference({1, 2}, {2, 3})", "Bounded symmetric difference."),
    finite_builtin("cartesian_product", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::FiniteSet), ("right", ArgDomain::FiniteSet)], ReturnKind::FiniteSet, "cartesian_product({1}, {2})", "Bounded Cartesian product as a set of tuples."),
    finite_builtin("power_set", Arity { min: 1, max: Some(1) }, &[("set", ArgDomain::FiniteSet)], ReturnKind::FiniteSet, "power_set({1, 2})", "Power set for at most twelve input elements."),
    finite_builtin("indexed_union", Arity { min: 1, max: Some(1) }, &[("family", ArgDomain::FiniteSetFamily)], ReturnKind::FiniteSet, "indexed_union([{1}, {2}])", "Union a bounded family of explicit finite sets."),
    finite_builtin("indexed_intersection", Arity { min: 1, max: Some(1) }, &[("family", ArgDomain::FiniteSetFamily)], ReturnKind::FiniteSet, "indexed_intersection([{1, 2}, {2}])", "Intersect a nonempty bounded family of explicit finite sets."),
    finite_builtin("indicator", Arity { min: 2, max: Some(2) }, &[("set", ArgDomain::FiniteSet), ("value", ArgDomain::Any)], ReturnKind::ExactInt, "indicator({1, 2}, 2)", "Exact 0/1 finite-set indicator."),
    truth_builtin("logical_not", Arity { min: 1, max: Some(1) }, &[("value", ArgDomain::TruthOrBool)], "logical_not(Truth.unknown)", "Strong-Kleene negation."),
    truth_builtin("logical_and", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::TruthOrBool), ("right", ArgDomain::TruthOrBool)], "logical_and(Truth.unknown, false)", "Strong-Kleene conjunction."),
    truth_builtin("logical_or", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::TruthOrBool), ("right", ArgDomain::TruthOrBool)], "logical_or(Truth.unknown, true)", "Strong-Kleene disjunction."),
    truth_builtin("logical_xor", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::TruthOrBool), ("right", ArgDomain::TruthOrBool)], "logical_xor(true, false)", "Three-valued exclusive-or."),
    truth_builtin("implies", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::TruthOrBool), ("right", ArgDomain::TruthOrBool)], "implies(Truth.unknown, false)", "Strong-Kleene implication."),
    truth_builtin("iff", Arity { min: 2, max: Some(2) }, &[("left", ArgDomain::TruthOrBool), ("right", ArgDomain::TruthOrBool)], "iff(true, true)", "Strong-Kleene biconditional."),
    finite_quantifier("forall", "forall({1, 2}, lambda x: x > 0)", "Universal quantification over an explicit FiniteSet."),
    finite_quantifier("exists", "exists({1, 2}, lambda x: x == 2)", "Existential quantification over an explicit FiniteSet."),
    finite_quantifier("exists_unique", "exists_unique({1, 2}, lambda x: x == 2)", "Unique-existence quantification over an explicit FiniteSet."),
    // ---- free builtins: public scientific scalar domains ----
    NativeSignature {
        module: NativeModule::Builtin,
        name: "complex",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 0, max: Some(2) },
        params: &[("real", ArgDomain::Number), ("imag", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "zero to two finite f64-representable real components, or one complex value",
        returns: ReturnKind::Domain("complex"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "complex(1.5, -2.0)",
        doc: "Finite approximate complex scalar with checked arithmetic and C99 branch conventions.",
    },
    domain_builtin(
        "Algebraic",
        Arity { min: 3, max: Some(3) },
        &[("coefficients", ArgDomain::ExactIntIterable), ("lower", ArgDomain::Number), ("upper", ArgDomain::Number)],
        "primitive bounded integer polynomial and exact rational isolating interval containing exactly one real root",
        ReturnKind::Domain("algebraic"),
        ShapeBehavior::Constructor,
        "Algebraic([-2, 0, 1], 1, 2)",
        "Certified exact real algebraic number represented by a square-free polynomial and isolating interval.",
    ),
    domain_builtin(
        "algebraic",
        Arity { min: 3, max: Some(3) },
        &[("coefficients", ArgDomain::ExactIntIterable), ("lower", ArgDomain::Number), ("upper", ArgDomain::Number)],
        "primitive bounded integer polynomial and exact rational isolating interval containing exactly one real root",
        ReturnKind::Domain("algebraic"),
        ShapeBehavior::Constructor,
        "algebraic([-2, 0, 1], 1, 2)",
        "Lowercase exact algebraic-real constructor.",
    ),
    NativeSignature {
        module: NativeModule::Builtin,
        name: "interval",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("lower", ArgDomain::Number), ("upper", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "one finite real point or two ordered finite f64-representable endpoints",
        returns: ReturnKind::Domain("interval"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "interval(-0.1, 0.1)",
        doc: "Certified closed f64 interval with outward-rounded arithmetic and transcendentals.",
    },
    domain_builtin(
        "real_ball",
        Arity { min: 1, max: Some(2) },
        &[("midpoint", ArgDomain::Number), ("radius", ArgDomain::Number)],
        "finite f64 midpoint and optional nonnegative finite radius",
        ReturnKind::Domain("real_ball"),
        ShapeBehavior::Constructor,
        "real_ball(1.0, 0.01)",
        "Certified outward-rounded real ball for validated approximate computation.",
    ),
    domain_builtin(
        "Quantity",
        Arity { min: 2, max: Some(2) },
        &[("value", ArgDomain::Number), ("unit", ArgDomain::StrictText)],
        "finite f64 value and a supported SI-derived unit expression",
        ReturnKind::Domain("quantity"),
        ShapeBehavior::Constructor,
        "Quantity(1.0, \"km\")",
        "Physical quantity stored in SI base dimensions.",
    ),
    domain_builtin(
        "quantity",
        Arity { min: 2, max: Some(2) },
        &[("value", ArgDomain::Number), ("unit", ArgDomain::StrictText)],
        "finite f64 value and a supported SI-derived unit expression",
        ReturnKind::Domain("quantity"),
        ShapeBehavior::Constructor,
        "quantity(1.0, \"km\")",
        "Lowercase physical-quantity constructor.",
    ),
    domain_builtin(
        "to_quantity",
        Arity { min: 2, max: Some(2) },
        &[("value", ArgDomain::Number), ("unit", ArgDomain::StrictText)],
        "finite f64 value and a supported SI-derived unit expression",
        ReturnKind::Domain("quantity"),
        ShapeBehavior::Constructor,
        "to_quantity(1.0, \"km\")",
        "Construct a physical quantity in a named unit.",
    ),
    domain_builtin(
        "convert_unit",
        Arity { min: 2, max: Some(2) },
        &[("quantity", ArgDomain::Any), ("unit", ArgDomain::StrictText)],
        "physical quantity and a dimension-compatible supported unit expression",
        ReturnKind::Float,
        ShapeBehavior::ScalarOnly,
        "convert_unit(quantity(1.0, \"km\"), \"m\")",
        "Return the quantity's numeric value expressed in the target unit.",
    ),
    domain_builtin(
        "to_unit",
        Arity { min: 2, max: Some(2) },
        &[("quantity", ArgDomain::Any), ("unit", ArgDomain::StrictText)],
        "physical quantity and a dimension-compatible supported unit expression",
        ReturnKind::Float,
        ShapeBehavior::ScalarOnly,
        "to_unit(quantity(1.0, \"km\"), \"m\")",
        "Alias for convert_unit.",
    ),
    NativeSignature {
        module: NativeModule::Builtin,
        name: "quaternion",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 0, max: Some(4) },
        params: &[("w", ArgDomain::Number), ("x", ArgDomain::Number), ("y", ArgDomain::Number), ("z", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "zero to four finite f64-representable Hamilton components, or one quaternion",
        returns: ReturnKind::Domain("quaternion"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "quaternion(1.0, 0.0, 0.0, 0.0)",
        doc: "Finite approximate Hamilton quaternion with checked algebra and rotation operations.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "modint",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("value", ArgDomain::Int), ("modulus", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integer value and modulus in 2..=2^63",
        returns: ReturnKind::Domain("modint"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "modint(10, 7)",
        doc: "Canonical exact residue class with checked same-modulus arithmetic, inverses, and powers.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "Modular",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("value", ArgDomain::Int), ("modulus", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integer value and modulus in 2..=2^63",
        returns: ReturnKind::Domain("modint"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "Modular(10, 7)",
        doc: "Canonical exact residue class with checked same-modulus arithmetic, inverses, and powers.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "decimal",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Any)],
        keywords: KeywordPolicy::Only(&["precision", "rounding"]),
        domain: "decimal string or exact integer; precision 1..=4933; half_even or half_up",
        returns: ReturnKind::Domain("decimal"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "decimal(\"1.25\", precision=28, rounding=\"half_even\")",
        doc: "Exact decimal input with an explicit bounded significant-digit arithmetic context.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "rotate",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("rotation", ArgDomain::Any), ("vector", ArgDomain::NumericIterable)],
        keywords: KeywordPolicy::Rejected,
        domain: "nonzero quaternion and a finite length-3 real vector",
        returns: ReturnKind::FloatList,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "rotate(quaternion(1.0), [1.0, 2.0, 3.0])",
        doc: "Rotate a three-vector by the orientation represented by a nonzero quaternion.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "slerp",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 3, max: Some(3) },
        params: &[("start", ArgDomain::Any), ("end", ArgDomain::Any), ("t", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "two nonzero quaternions and finite t in [0, 1]",
        returns: ReturnKind::Domain("quaternion"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "slerp(quaternion(1.0), quaternion(0.0, 0.0, 0.0, 1.0), 0.5)",
        doc: "Shortest-path normalized spherical interpolation between orientations.",
    },
    // ---- free builtins: tensor/embedding ops ----
    NativeSignature {
        module: NativeModule::Builtin,
        name: "tensor",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("data", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["dtype"]),
        domain: "uniform nested numeric or bool data with optional matching f64/bool dtype; bounded rank/elements",
        returns: ReturnKind::Tensor,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "tensor([true, false], dtype=\"bool\")",
        doc: "Build a typed Tensor from rectangular nested data.",
    },
    tensor_op(
        NativeModule::Builtin,
        "matmul",
        &[("a", ArgDomain::TensorLike), ("b", ArgDomain::TensorLike)],
        Arity { min: 2, max: Some(2) },
        "2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise",
        ReturnKind::Tensor,
        ShapeBehavior::Contraction,
        "matmul(eye(2), ones([2, 2]))",
        "Matrix product (or matrix·vector), shape-checked.",
    ),
    sparse_runtime(
        "sparse",
        &[("rows", ArgDomain::Int), ("cols", ArgDomain::Int), ("row_indices", ArgDomain::ExactIntIterable), ("col_indices", ArgDomain::ExactIntIterable), ("values", ArgDomain::NumericIterable)],
        Arity { min: 5, max: Some(5) },
        "validated finite COO triplets canonicalized to immutable CSR under shape and nnz ceilings",
        ReturnKind::SparseMatrixRecord,
        ShapeBehavior::Constructor,
        "sparse(2, 2, [0, 1], [0, 1], [1.0, 2.0])",
        "Construct a first-class canonical sparse CSR matrix.",
    ),
    sparse_runtime(
        "sparse_matmul",
        &[("matrix", ArgDomain::SparseMatrix), ("operand", ArgDomain::Any)],
        Arity { min: 2, max: Some(2) },
        "CSR times CSR or a dense real vector/matrix under exact work and fill ceilings",
        ReturnKind::SparseProduct,
        ShapeBehavior::Contraction,
        "sparse_matmul(sparse(1, 1, [0], [0], [2.0]), sparse(1, 1, [0], [0], [3.0]))",
        "Sparse-preserving product; dense operands produce dense tensors.",
    ),
    sparse_runtime(
        "sparse_solve",
        &[("matrix", ArgDomain::SparseMatrix), ("rhs", ArgDomain::Any)],
        Arity { min: 2, max: Some(2) },
        "square finite CSR system and length-matching dense real right-hand side",
        ReturnKind::Vector,
        ShapeBehavior::Contraction,
        "sparse_solve(sparse(1, 1, [0], [0], [2.0]), [4.0])",
        "Solve through bounded pivoted sparse LU without densification.",
    ),
    sparse_runtime(
        "sparse_transpose",
        &[("matrix", ArgDomain::SparseMatrix)],
        Arity { min: 1, max: Some(1) },
        "canonical CSR matrix under shape and nnz ceilings",
        ReturnKind::SparseMatrixRecord,
        ShapeBehavior::Decomposition,
        "sparse_transpose(sparse(1, 2, [0], [1], [2.0]))",
        "Transpose while preserving canonical CSR storage.",
    ),
    sparse_runtime(
        "sparse_lu",
        &[("matrix", ArgDomain::SparseMatrix)],
        Arity { min: 1, max: Some(1) },
        "square finite CSR matrix under pivot-search, work, and factor-fill ceilings",
        ReturnKind::SparseLu,
        ShapeBehavior::Decomposition,
        "sparse_lu(sparse(1, 1, [0], [0], [2.0]))",
        "Return sparse L/U factors and row permutation.",
    ),
    sparse_runtime(
        "sparse_lstsq",
        &[("matrix", ArgDomain::SparseMatrix), ("rhs", ArgDomain::Any)],
        Arity { min: 2, max: Some(2) },
        "finite CSR design matrix and length-matching dense real right-hand side",
        ReturnKind::Vector,
        ShapeBehavior::Contraction,
        "sparse_lstsq(sparse(2, 1, [0, 1], [0, 0], [1.0, 1.0]), [1.0, 3.0])",
        "Sparse normal-equation least squares with typed rank deficiency.",
    ),
    sparse_runtime(
        "sparse_eigs",
        &[("matrix", ArgDomain::SparseMatrix), ("iterations", ArgDomain::Int), ("tolerance", ArgDomain::Number)],
        Arity { min: 1, max: Some(3) },
        "square finite CSR matrix, optional bounded positive iterations and finite positive tolerance",
        ReturnKind::SparseEigen,
        ShapeBehavior::Decomposition,
        "sparse_eigs(sparse(2, 2, [0, 1], [0, 1], [4.0, 1.0]), 100, 0.0000000001)",
        "Dominant sparse eigenpair with residual and convergence evidence.",
    ),
    tensor_op(
        NativeModule::Builtin,
        "dot",
        &[("a", ArgDomain::TensorLike), ("b", ArgDomain::TensorLike)],
        Arity { min: 2, max: Some(2) },
        "two equal-length 1-D vectors (bounded reduction work)",
        ReturnKind::Float,
        ShapeBehavior::Reduction,
        "dot(tensor([1.0, 2.0]), tensor([3.0, 4.0]))",
        "Dot product of two vectors.",
    ),
    tensor_op(
        NativeModule::Builtin,
        "zeros",
        &[("shape", ArgDomain::Shape)],
        Arity { min: 1, max: Some(1) },
        "nonnegative exact int or list/tuple of them (bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "zeros([2, 3])",
        "Tensor of zeros with the given shape.",
    ),
    tensor_op(
        NativeModule::Builtin,
        "ones",
        &[("shape", ArgDomain::Shape)],
        Arity { min: 1, max: Some(1) },
        "nonnegative exact int or list/tuple of them (bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "ones(3)",
        "Tensor of ones with the given shape.",
    ),
    tensor_op(
        NativeModule::Builtin,
        "eye",
        &[("n", ArgDomain::Shape)],
        Arity { min: 1, max: Some(1) },
        "one nonnegative exact int dimension (bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "eye(2)",
        "n×n identity matrix.",
    ),
    tensor_op(
        NativeModule::Builtin,
        "arange",
        &[("stop", ArgDomain::Int)],
        Arity { min: 1, max: Some(1) },
        "exact integer stop (negative yields an empty tensor; bounded elements)",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "arange(4)",
        "1-D tensor of 0.0..stop-1.",
    ),
    tensor_transform(
        "full",
        Arity { min: 2, max: Some(2) },
        &[("shape", ArgDomain::Shape), ("value", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "bounded shape and finite numeric, bool, or complex fill value",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "full([2, 2], 3.0)",
        "Build a typed dense tensor filled with one value.",
    ),
    tensor_transform(
        "reshape",
        Arity { min: 2, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("shape", ArgDomain::Shape)],
        KeywordPolicy::Rejected,
        "Tensor and bounded shape with exactly the same element count",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "reshape(arange(6), [2, 3])",
        "Reshape contiguous storage without changing element order.",
    ),
    tensor_transform(
        "flatten",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "Tensor or ordinary list; tensors preserve dtype",
        ReturnKind::Any,
        ShapeBehavior::Constructor,
        "flatten(reshape(arange(6), [2, 3]))",
        "Flatten a Tensor to rank one or flatten one level of a list.",
    ),
    tensor_transform(
        "squeeze",
        Arity { min: 1, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "Tensor and optional singleton axis",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "squeeze(zeros([1, 2, 1]))",
        "Remove singleton dimensions.",
    ),
    tensor_transform(
        "unsqueeze",
        Arity { min: 2, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("axis", ArgDomain::Int)],
        KeywordPolicy::Rejected,
        "Tensor and insertion axis",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "unsqueeze(arange(3), 0)",
        "Insert a singleton dimension.",
    ),
    tensor_transform(
        "transpose_axes",
        Arity { min: 1, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("axes", ArgDomain::ExactIntIterable)],
        KeywordPolicy::Rejected,
        "Tensor and optional complete signed-axis permutation",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "transpose_axes(reshape(arange(6), [2, 3]), [1, 0])",
        "Permute tensor axes into new contiguous storage.",
    ),
    tensor_transform(
        "broadcast_to",
        Arity { min: 2, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("shape", ArgDomain::Shape)],
        KeywordPolicy::Rejected,
        "Tensor and compatible higher-rank bounded shape",
        ReturnKind::Tensor,
        ShapeBehavior::Elementwise,
        "broadcast_to(tensor([1.0, 2.0]), [2, 2])",
        "Materialize NumPy-compatible broadcasting.",
    ),
    tensor_transform(
        "broadcast_arrays",
        Arity { min: 1, max: None },
        &[("tensors", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "one tensor list or variadic broadcast-compatible tensors",
        ReturnKind::Any,
        ShapeBehavior::Elementwise,
        "broadcast_arrays(tensor([[1.0], [2.0]]), tensor([3.0, 4.0]))",
        "Broadcast all tensors to their common bounded shape.",
    ),
    tensor_transform(
        "concatenate",
        Arity { min: 1, max: Some(2) },
        &[("tensors", ArgDomain::List), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "nonempty same-rank, same-dtype tensor list with matching non-concatenated dimensions",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "concatenate([arange(2), arange(3)])",
        "Concatenate tensors along one axis.",
    ),
    tensor_transform(
        "concat",
        Arity { min: 1, max: Some(2) },
        &[("tensors", ArgDomain::List), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "same contract as concatenate",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "concat([arange(2), arange(3)])",
        "Alias for concatenate.",
    ),
    tensor_transform(
        "stack",
        Arity { min: 1, max: Some(2) },
        &[("tensors", ArgDomain::List), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "nonempty identical-shape, same-dtype tensor list",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "stack([arange(3), arange(3)])",
        "Stack tensors along a new axis.",
    ),
    tensor_transform(
        "batch",
        Arity { min: 1, max: Some(2) },
        &[("tensors", ArgDomain::List), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "same contract as stack",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "batch([arange(3), arange(3)])",
        "Build a dense batch by stacking equal-shape tensors.",
    ),
    tensor_transform(
        "split",
        Arity { min: 2, max: Some(3) },
        &[("tensor", ArgDomain::Any), ("sections", ArgDomain::Int), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "Tensor, bounded positive section count exactly dividing the selected axis",
        ReturnKind::Any,
        ShapeBehavior::Constructor,
        "split(arange(6), 3)",
        "Split a tensor into equal contiguous sections.",
    ),
    tensor_transform(
        "slice",
        Arity { min: 3, max: Some(5) },
        &[("tensor", ArgDomain::Any), ("start", ArgDomain::Int), ("stop", ArgDomain::Int), ("step", ArgDomain::Int), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["step", "axis"]),
        "Tensor and bounded Python-style signed slice coordinates",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "slice(arange(6), 1, 5, 2)",
        "Copy a signed-step slice along one axis.",
    ),
    tensor_transform(
        "index",
        Arity { min: 2, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("indices", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "Tensor and exact integer or prefix index tuple/list",
        ReturnKind::Any,
        ShapeBehavior::Introspection,
        "index(reshape(arange(6), [2, 3]), [1, 2])",
        "Read a scalar or trailing subtensor by signed prefix indices.",
    ),
    tensor_transform(
        "gather",
        Arity { min: 2, max: Some(3) },
        &[("tensor", ArgDomain::Any), ("indices", ArgDomain::ExactIntIterable), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "Tensor and bounded signed integer index list",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "gather(arange(4), [3, 1])",
        "Gather positions along one axis.",
    ),
    tensor_transform(
        "scatter",
        Arity { min: 3, max: Some(4) },
        &[("tensor", ArgDomain::Any), ("indices", ArgDomain::ExactIntIterable), ("updates", ArgDomain::Any), ("axis", ArgDomain::Int)],
        KeywordPolicy::Only(&["axis"]),
        "Tensor, bounded signed indices, and same-dtype updates of the gathered shape",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "scatter(arange(4), [1, 3], tensor([9.0, 8.0]))",
        "Return an immutable tensor with indexed updates applied.",
    ),
    tensor_transform(
        "einsum",
        Arity { min: 2, max: Some(3) },
        &[("specification", ArgDomain::StrictText), ("operand", ArgDomain::Any), ("other_operand", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "explicit-output ASCII-label Einstein notation over one or two same-dtype f64 or complex tensors",
        ReturnKind::Tensor,
        ShapeBehavior::Contraction,
        "einsum(\"ij,jk->ik\", eye(2), ones([2, 2]))",
        "Bounded Einstein summation with exact shape validation.",
    ),
    tensor_transform(
        "tensordot",
        Arity { min: 2, max: Some(3) },
        &[("left", ArgDomain::Any), ("right", ArgDomain::Any), ("axes", ArgDomain::Int)],
        KeywordPolicy::Only(&["axes"]),
        "matching f64 or complex tensors and bounded trailing/leading contraction-axis count",
        ReturnKind::Tensor,
        ShapeBehavior::Contraction,
        "tensordot(eye(2), ones([2, 2]), 1)",
        "Contract the final left and initial right axes.",
    ),
    tensor_transform(
        "contiguous",
        Arity { min: 1, max: Some(1) },
        &[("tensor", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "native Tensor (already row-major contiguous by invariant)",
        ReturnKind::Tensor,
        ShapeBehavior::Introspection,
        "contiguous(arange(3))",
        "Return the tensor unchanged; all native tensors are contiguous.",
    ),
    tensor_transform(
        "device",
        Arity { min: 1, max: Some(1) },
        &[("tensor", ArgDomain::Any)],
        KeywordPolicy::Rejected,
        "native Tensor",
        ReturnKind::Text,
        ShapeBehavior::Introspection,
        "device(arange(3))",
        "Report the honest native backend device (`cpu`).",
    ),
    tensor_transform(
        "to_device",
        Arity { min: 2, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("device", ArgDomain::StrictText)],
        KeywordPolicy::Rejected,
        "native Tensor and `cpu` or `auto`; unsupported devices fail loudly",
        ReturnKind::Tensor,
        ShapeBehavior::Introspection,
        "to_device(arange(3), \"cpu\")",
        "Select the native CPU device without fake accelerator transfers.",
    ),
    tensor_transform(
        "to_dtype",
        Arity { min: 2, max: Some(2) },
        &[("tensor", ArgDomain::Any), ("dtype", ArgDomain::StrictText)],
        KeywordPolicy::Rejected,
        "native Tensor and f64, bool, or complex dtype with checked conversion",
        ReturnKind::Tensor,
        ShapeBehavior::Elementwise,
        "to_dtype(arange(3), \"complex\")",
        "Convert tensor elements to a supported dtype.",
    ),
    NativeSignature {
        module: NativeModule::Builtin,
        name: "shape",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Rejected,
        domain: "a Tensor/Embedding/list (scalars report [])",
        returns: ReturnKind::IntList,
        shape: ShapeBehavior::Introspection,
        effects: &[],
        example: "shape(zeros([2, 3]))",
        doc: "Dimensions of a tensor as a list of ints.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "dtype",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("tensor", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "Tensor with an explicit runtime dtype",
        returns: ReturnKind::Text,
        shape: ShapeBehavior::Introspection,
        effects: &[],
        example: "dtype(tensor([true, false]))",
        doc: "Return the tensor dtype (`f64`, `bool`, or `complex`).",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "where",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity: Arity { min: 3, max: Some(3) },
        params: &[("condition", ArgDomain::Any), ("when_true", ArgDomain::Any), ("when_false", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "broadcastable bool condition and same-dtype f64, bool, or complex branches",
        returns: ReturnKind::Tensor,
        shape: ShapeBehavior::ElementwiseBinary,
        effects: &[],
        example: "where(tensor([true, false]), tensor([1.0, 2.0]), 0.0)",
        doc: "Select broadcast branch elements using a boolean tensor condition.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "any",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("values", ArgDomain::Any)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "ordinary iterable, or bool Tensor with optional signed axis/keepdims",
        returns: ReturnKind::BoolOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "any(tensor([true, false]))",
        doc: "Whether any element is true; bool tensors support axis reduction.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "all",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("values", ArgDomain::Any)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "ordinary iterable, or bool Tensor with optional signed axis/keepdims",
        returns: ReturnKind::BoolOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "all(tensor([true, false]))",
        doc: "Whether every element is true; bool tensors support axis reduction.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "embed",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "embedding",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("text", ArgDomain::Text)],
        keywords: KeywordPolicy::Rejected,
        domain: "any string (deterministic hash embedder unless a model is configured)",
        returns: ReturnKind::Tensor,
        shape: ShapeBehavior::Constructor,
        effects: &["model.embed"],
        example: "embed(\"sema native registry\")",
        doc: "Embed text as a rank-1 tensor via the configured embedding seam.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "mean",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("values", ArgDomain::NumericIterable)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "non-empty iterable, or finite f64/complex tensor with optional integer axis/keepdims",
        returns: ReturnKind::NumberOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "mean([1.0, 2.0, 4.0])",
        doc: "Mean; exact rational for exact inputs, float once any float enters, or deterministic complex tensor reduction.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "sum",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("values", ArgDomain::NumericIterable), ("start", ArgDomain::Number)],
        keywords: KeywordPolicy::Only(&["start", "axis", "keepdims"]),
        domain: "iterable plus optional start, or finite f64/complex tensor with optional integer axis/keepdims",
        returns: ReturnKind::NumberOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "sum([1, 2, 3], start=4)",
        doc: "Sum; exact for exact inputs, float once any float enters, or deterministic complex tensor reduction.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "min",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: None },
        params: &[("values", ArgDomain::Any)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "orderable values, or non-empty finite f64 Tensor",
        returns: ReturnKind::MatchInput,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "min([3, 1, 2])",
        doc: "Minimum value, with signed-axis tensor reduction support.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "max",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: None },
        params: &[("values", ArgDomain::Any)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "orderable values, or non-empty finite f64 Tensor",
        returns: ReturnKind::MatchInput,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "max([3, 1, 2])",
        doc: "Maximum value, with signed-axis tensor reduction support.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "prod",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("tensor", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "finite f64/complex Tensor; empty products use the dtype's one identity",
        returns: ReturnKind::MatchInput,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "prod(tensor([2.0, 3.0, 4.0]))",
        doc: "Deterministic product over all elements or one signed axis.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "argmin",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("tensor", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "non-empty finite f64 Tensor; first index wins ties",
        returns: ReturnKind::IntOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "argmin(tensor([3.0, 1.0, 2.0]))",
        doc: "Index of the first minimum over all elements or one signed axis.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "argmax",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("tensor", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["axis", "keepdims"]),
        domain: "non-empty finite f64 Tensor; first index wins ties",
        returns: ReturnKind::IntOrTensor,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "argmax(tensor([3.0, 1.0, 2.0]))",
        doc: "Index of the first maximum over all elements or one signed axis.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "divmod",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "arithmetic",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("a", ArgDomain::Number), ("b", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "numbers with a nonzero divisor",
        returns: ReturnKind::NumberPair,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "divmod(9, 4)",
        doc: "Python-compatible floored quotient/remainder pair (a//b, a%b); exact for exact operands.",
    },
    // ---- Lean 4: bounded effectful external kernel adapter ----
    NativeSignature {
        module: NativeModule::Lean,
        name: "check",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "formal",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("source", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "one or more complete unindented LF-only named theorem declarations in UTF-8 Lean source up to 256 KiB; ordinary strings only; no example/sorry/axiom/notation/unsafe/metaprogram/environment/native-evaluation commands; exact Lean 4.10.0; zero diagnostics; bounded output and 15 s wall time; PATH checks stay CheckedUntrusted; every pinned root-owned toolchain fails closed to Unavailable before execution until a deny-default isolated runner is qualified",
        returns: ReturnKind::LeanCheck,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["proc.run"],
        example: "lean.check(\"theorem sema_registry_ok : True := True.intro\")",
        doc: "Check an allowlisted named-theorem fragment with Lean 4.10.0; examples are rejected because Lean does not persist them as replayable proof roots. PATH execution is explicitly CheckedUntrusted, pinned execution is currently unavailable on every platform, and AuthenticatedConfined/Verified stay reserved until the isolated-runner qualification contract is satisfied.",
    },
    NativeSignature {
        module: NativeModule::Lean,
        name: "is_verified",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "formal",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("evidence", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "an authenticated in-process LeanCheckResult; copied fields, JSON, dictionaries, and nominal lookalikes return false",
        returns: ReturnKind::Bool,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "lean.is_verified(None)",
        doc: "Return true only for origin-authenticated, immutable, kernel-checked, process-clean, confined, certificate-replayed Verified evidence; false for every current adapter result because pinned execution and both authenticated statuses remain unavailable.",
    },
    // ---- LaTeX: bounded pure console math rendering ----
    NativeSignature {
        module: NativeModule::Latex,
        name: "render",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "rendering",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("source", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "UTF-8 LaTeX math source up to 4,096 bytes inside the pinned txm 0.1.4 grammar (fractions, roots, sums, integrals, limits, binomials, matrix/pmatrix/bmatrix, sub/superscripts, Greek and operator glyphs); parse or render failures are a typed LatexError carrying the renderer's message; rendered output is bounded at 64 KiB",
        returns: ReturnKind::Text,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "latex.render(\"E = mc^2\")",
        doc: "Render a LaTeX math expression to a newline-terminated multi-line Unicode block with the pinned txm 0.1.4 layout engine.",
    },
    NativeSignature {
        module: NativeModule::Latex,
        name: "of",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "rendering",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact int, canonical rational, finite float, complex scalar, numeric list/tuple (row vector or equal-length rows), rank-1/2 f64/complex Tensor, or an equation value lowered to its symbolic Sym form; output is bounded at 4,096 bytes and every unsupported kind is a typed LatexError naming the kind",
        returns: ReturnKind::Text,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "latex.of(QQ(1, 2))",
        doc: "Serialize a Sema value to LaTeX math source (\\frac for rationals and quotients, pmatrix for vectors/matrices, x^{n}/\\sqrt/\\sin for symbolic equation bodies); latex.render(latex.of(x)) is the pretty-print path.",
    },
    // ---- Python: typed, bounded, resource-scoped persistent-worker bridge ----
    NativeSignature {
        module: NativeModule::Python,
        name: "import",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "interop",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("module", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "one nonempty dotted ASCII module name, at most 512 UTF-8 bytes",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["ffi.call"],
        example: "python.import(\"builtins\")",
        doc: "Import a Python module through the governed persistent worker and return an authenticated immutable object handle.",
    },
    NativeSignature {
        module: NativeModule::Python,
        name: "call",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "interop",
        arity: Arity { min: 3, max: Some(3) },
        params: &[("module", ArgDomain::StrictText), ("member", ArgDomain::StrictText), ("args", ArgDomain::List)],
        keywords: KeywordPolicy::Any,
        domain: "bounded dotted ASCII module, one ASCII member, explicit positional-argument list, and unique forwarded keywords",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["ffi.call"],
        example: "python.call(\"builtins\", \"len\", [[1, 2]])",
        doc: "Call one Python module member with explicit positional arguments and forwarded unique keyword arguments.",
    },
    NativeSignature {
        module: NativeModule::Python,
        name: "method",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "interop",
        arity: Arity { min: 3, max: Some(3) },
        params: &[("object", ArgDomain::Any), ("member", ArgDomain::StrictText), ("args", ArgDomain::List)],
        keywords: KeywordPolicy::Any,
        domain: "authenticated Python handle, one ASCII member, explicit positional-argument list, and unique forwarded keywords",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["ffi.call"],
        example: "python.method(python.import(\"builtins\"), \"dict\", [])",
        doc: "Resolve and call one exact member on an authenticated Python object handle.",
    },
    NativeSignature {
        module: NativeModule::Python,
        name: "attr",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "interop",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("object", ArgDomain::Any), ("member", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "authenticated Python handle and one ASCII member at most 256 UTF-8 bytes",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["ffi.call"],
        example: "python.attr(python.import(\"builtins\"), \"len\")",
        doc: "Resolve one exact member on an authenticated Python object handle.",
    },
    NativeSignature {
        module: NativeModule::Python,
        name: "str",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "interop",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("object", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "authenticated Python object handle",
        returns: ReturnKind::Text,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["ffi.call"],
        example: "python.str(python.import(\"builtins\"))",
        doc: "Return Python's bounded string representation of an authenticated handle.",
    },
    NativeSignature {
        module: NativeModule::Python,
        name: "free",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "interop",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("object", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "authenticated Python object handle",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::ScalarOnly,
        effects: &["ffi.call"],
        example: "python.free(python.import(\"builtins\"))",
        doc: "Release an authenticated Python object handle and propagate worker failures.",
    },
    // ---- equation-block exact/container/symbolic rounding ----
    equation_rounding(
        "floor",
        "floor(7 / 2)",
        "Greatest-integer rounding, applied recursively to numeric containers.",
    ),
    equation_rounding(
        "ceil",
        "ceil(-7 / 2)",
        "Least-integer rounding, applied recursively to numeric containers.",
    ),
    equation_rounding(
        "round",
        "round(5 / 2)",
        "Nearest-integer round-half-to-even, applied recursively to numeric containers.",
    ),
    equation_rounding(
        "trunc",
        "trunc(-7 / 2)",
        "Round toward zero, applied recursively to numeric containers.",
    ),
    equation_rounding(
        "fract",
        "fract(-7 / 2)",
        "Signed fractional part x - trunc(x), applied recursively to numeric containers.",
    ),
    // ---- equation-block bounded exact symbolic algebra ----
    NativeSignature {
        module: NativeModule::Equation,
        name: "normalize",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("expression", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact multivariate polynomial over QQ with at most 8 variables, degree 64, and 4096 terms",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "normalize((\"x\" + \"y\")^2)",
        doc: "Canonical expanded multivariate polynomial in deterministic lexicographic variable order.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "collect",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("expression", ArgDomain::Any), ("variable", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact multivariate polynomial over QQ and one symbolic collection variable",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "collect((\"x\" + \"y\")^2, \"x\")",
        doc: "Collect an exact multivariate polynomial by descending powers of one variable.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "resultant",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 3, max: Some(3) },
        params: &[
            ("left", ArgDomain::Any),
            ("right", ArgDomain::Any),
            ("variable", ArgDomain::Any),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "two bounded exact multivariate polynomials over QQ; Sylvester dimension at most 12",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "resultant(\"x\"^2 - \"y\", \"x\" - 1, \"x\")",
        doc: "Exact multivariate resultant using a bounded division-free Sylvester determinant.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "groebner",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("polynomials", ArgDomain::List),
            ("variables", ArgDomain::List),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "1..16 exact polynomials over QQ, 1..8 ordered variables, basis size at most 32 and at most 2048 Buchberger pairs",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "groebner([\"x\"^2 - \"y\", \"x\" * \"y\" - 1], [\"x\", \"y\"])",
        doc: "Reduced monic lexicographic Groebner basis from a bounded exact Buchberger computation.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "normal_form",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 3, max: Some(3) },
        params: &[
            ("expression", ArgDomain::Any),
            ("basis", ArgDomain::List),
            ("variables", ArgDomain::List),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "one exact polynomial, at most 32 exact basis polynomials, and 1..8 ordered variables",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "normal_form(\"x\"^2, [\"x\"^2 - \"y\"], [\"x\", \"y\"])",
        doc: "Deterministic exact multivariate remainder modulo an ordered polynomial basis.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "assumptions",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("expression", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded real symbolic expression with representable nonzero, nonnegative, or positive definedness conditions",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "assumptions(1 / \"x\")",
        doc: "Return the normalized explicit domain assumptions required by a symbolic expression.",
    },
    // ---- equation-block conditional symbolic calculus ----
    NativeSignature {
        module: NativeModule::Equation,
        name: "cancel",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("expression", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded real symbolic expressions with explicit representable side conditions",
        returns: ReturnKind::SymbolicConditional,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "cancel(\"x\" / \"x\")",
        doc: "Condition-aware cancellation returning the simplified expression and every required real-domain condition.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "integrate",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 2, max: Some(4) },
        params: &[
            ("expression", ArgDomain::Any),
            ("variable", ArgDomain::Any),
            ("lower", ArgDomain::Any),
            ("upper", ArgDomain::Any),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact rational powers plus affine exp/sin/cos/sinh/cosh/ln/sqrt/reciprocal forms; optional exact bounds must satisfy every side condition",
        returns: ReturnKind::SymbolicConditional,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "integrate(\"x\"^2, \"x\")",
        doc: "Exact conditional antiderivative for the bounded polynomial, rational-power, and affine-elementary fragment, or an exact definite integral when bounds are provided.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "limit",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 3, max: Some(4) },
        params: &[
            ("expression", ArgDomain::Any),
            ("variable", ArgDomain::Any),
            ("point", ArgDomain::Number),
            ("side", ArgDomain::Any),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact univariate rational functions or domain-valid continuous elementary expressions at an exact finite point; side is both, left, or right",
        returns: ReturnKind::SymbolicConditional,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "limit((\"x\"^2 - 1) / (\"x\" - 1), \"x\", 1)",
        doc: "Exact rational-function limit with one-sided pole behavior or substitution-checked continuous elementary limit, preserving source-domain conditions and typed unknown outcomes.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "series",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 4, max: Some(4) },
        params: &[
            ("expression", ArgDomain::Any),
            ("variable", ArgDomain::Any),
            ("point", ArgDomain::Number),
            ("order", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact univariate rational or differentiable elementary Taylor series at an exact finite point, order 0..=12; Laurent poles unsupported",
        returns: ReturnKind::SymbolicConditional,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "series(1 / (1 - \"x\"), \"x\", 0, 3)",
        doc: "Exact rational-recurrence or derivative-generated Taylor polynomial through the requested order with source-domain conditions.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "partial",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("expression", ArgDomain::Any), ("variable", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact/formal symbolic expression and one explicit differentiation variable",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "partial(sin(\"x\") * \"x\", \"x\")",
        doc: "Symbolic partial derivative using the checked product, chain, and power rules.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "taylor",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 4, max: Some(4) },
        params: &[
            ("expression", ArgDomain::Any),
            ("variable", ArgDomain::Any),
            ("point", ArgDomain::Number),
            ("order", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact univariate rational or differentiable elementary Taylor series at an exact finite point, order 0..=12",
        returns: ReturnKind::SymbolicConditional,
        shape: ShapeBehavior::Symbolic,
        effects: &[],
        example: "taylor(exp(\"x\"), \"x\", 0, 4)",
        doc: "Alias of the checked bounded Taylor-series kernel.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "symbolic.sum",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 4, max: Some(4) },
        params: &[
            ("expression", ArgDomain::Any),
            ("variable", ArgDomain::Any),
            ("lower", ArgDomain::Int),
            ("upper", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "exact symbolic expression over an inclusive finite i64 interval of at most 1024 terms",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "symbolic.sum(\"k\"^2, \"k\", 1, 4)",
        doc: "Exact bounded inclusive symbolic summation by checked substitution.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "symbolic.product",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "symbolic",
        arity: Arity { min: 4, max: Some(4) },
        params: &[
            ("expression", ArgDomain::Any),
            ("variable", ArgDomain::Any),
            ("lower", ArgDomain::Int),
            ("upper", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "exact symbolic expression over an inclusive finite i64 interval of at most 1024 terms",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "symbolic.product(\"k\", \"k\", 1, 5)",
        doc: "Exact bounded inclusive symbolic product by checked substitution.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "rewrite",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "formal",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("source", ArgDomain::Any), ("target", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "bounded exact ZZ polynomial identity: at most 8 variables, degree 32, 4096 terms, and i128 coefficients",
        returns: ReturnKind::Proof,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "rewrite((\"x\" + 1)^2, \"x\"^2 + 2*\"x\" + 1)",
        doc: "Produce and independently replay an exact polynomial identity certificate authorizing the requested rewrite; never returns Proved from producer output alone.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "is_prime",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact non-negative integer through 2^32-1; deterministic bounded trial division",
        returns: ReturnKind::Bool,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "is_prime(104729)",
        doc: "Deterministic bounded primality predicate; larger integers return typed NotImplemented.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "factorint",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact positive integer through 2^32-1; deterministic bounded trial division",
        returns: ReturnKind::Factorization,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "factorint(360)",
        doc: "Exact prime factorization as sorted (prime, exponent) pairs; zero and negatives fail typed.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "next_prime",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact non-negative integer through 2^32-1; result must remain inside the bounded profile",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "next_prime(100)",
        doc: "Least prime strictly greater than value under a bounded deterministic candidate search.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "prev_prime",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integer in 3..=2^32-1; deterministic bounded candidate search",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "prev_prime(100)",
        doc: "Greatest prime strictly less than value; integers <= 2 fail with DomainError.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "totient",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact positive integer through 2^32-1; deterministic bounded factorization",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "totient(36)",
        doc: "Exact Euler totient; zero, negatives, and integers above the bounded profile fail typed.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "divisors",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact positive integer through 2^32-1; deterministic bounded factorization",
        returns: ReturnKind::IntList,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "divisors(36)",
        doc: "All positive divisors in strictly increasing canonical order.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "divisor_count",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact positive integer through 2^32-1; deterministic bounded factorization",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "divisor_count(360)",
        doc: "Exact count of positive divisors from the canonical prime factorization.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "mobius",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact positive integer through 2^32-1; deterministic bounded factorization",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "mobius(30)",
        doc: "Exact Möbius function in {-1, 0, 1}; repeated prime factors map to zero.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "mod_inverse",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("value", ArgDomain::Int), ("modulus", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integers under the 16,384-bit ceiling, modulus >= 2, and gcd(value, modulus) = 1",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "mod_inverse(-3, 11)",
        doc: "Canonical modular inverse in 0..modulus via bounded extended Euclid.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "crt",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("moduli", ArgDomain::ExactIntIterable),
            ("residues", ArgDomain::ExactIntIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "equal-length exact integer lists with 0..=256 positive moduli and a consistent generalized CRT system; combined modulus <= 16,384 bits",
        returns: ReturnKind::ExactIntPair,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "crt([3, 5, 7], [2, 3, 2])",
        doc: "Generalized Chinese remainder merge returning the least nonnegative solution and LCM modulus; consistent non-coprime systems are supported.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "chinese_remainder",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("moduli", ArgDomain::ExactIntIterable),
            ("residues", ArgDomain::ExactIntIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "equal-length exact integer lists with 0..=256 positive moduli and a consistent generalized CRT system; combined modulus <= 16,384 bits",
        returns: ReturnKind::ExactIntPair,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "chinese_remainder([6, 8], [4, 4])",
        doc: "Alias of crt, returning the canonical solution and combined modulus.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "prime_nth",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("index", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integer index in 1..=100,000; deterministic bounded sieve",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "prime_nth(25)",
        doc: "The index-th prime, 1-indexed (prime_nth(1) = 2), from a preflighted deterministic sieve.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "prime",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("index", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integer index in 1..=100,000; deterministic bounded sieve",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "prime(25)",
        doc: "Alias of prime_nth.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "prime_count",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact non-negative integer through 2,000,000; deterministic bounded sieve",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "prime_count(100)",
        doc: "Exact prime-counting function pi(value) over the bounded sieve profile.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "primepi",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "number_theory",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact non-negative integer through 2,000,000; deterministic bounded sieve",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "primepi(541)",
        doc: "Alias of prime_count.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "interpolate",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "interpolation",
        arity: Arity { min: 3, max: Some(3) },
        params: &[
            ("xs", ArgDomain::NumericIterable),
            ("ys", ArgDomain::NumericIterable),
            ("x", ArgDomain::Number),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "1..=64 distinct knots with equal-length values and a scalar query; all-exact inputs stay exact under the 16,384-bit ceiling, any float input evaluates in strict finite f64",
        returns: ReturnKind::Number,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "interpolate([0, 1, 2], [1, 3, 7], 4)",
        doc: "Evaluate the unique degree <= n-1 interpolating polynomial (Newton form) at the query point; duplicate knots and non-finite values fail typed.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "polynomial_interpolate",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "interpolation",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("xs", ArgDomain::NumericIterable),
            ("ys", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "1..=64 distinct knots with equal-length values; all-exact inputs stay exact under the 16,384-bit ceiling, any float input evaluates in strict finite f64",
        returns: ReturnKind::NumberList,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "polynomial_interpolate([0, 1, 2], [1, 3, 7])",
        doc: "Ascending monomial coefficients (exactly one per sample point) of the unique interpolating polynomial; entry i multiplies x^i and trailing zeros are kept.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "prove_bezout",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "formal",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("left", ArgDomain::Int), ("right", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "exact integers of at most 4,096 bits; producer and independent checker each allow at most 10,000 Euclidean steps",
        returns: ReturnKind::Proof,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "prove_bezout(-240, 46)",
        doc: "Produce and independently replay an exact ZZ certificate that left*x + right*y equals the canonical nonnegative gcd. Results expose typed certificate_data and a domain-separated SHA-256 proof_ref while retaining legacy certificate text and legacy_proof_ref for migration; unsupported bounds return Unknown.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "verify_bezout",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "formal",
        arity: Arity { min: 5, max: Some(5) },
        params: &[
            ("left", ArgDomain::Int),
            ("right", ArgDomain::Int),
            ("gcd", ArgDomain::Int),
            ("left_coefficient", ArgDomain::Int),
            ("right_coefficient", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "caller-supplied v1/ZZ Bézout fields, each at most 4,096 bits; independent checker allows at most 10,000 Euclidean steps",
        returns: ReturnKind::Proof,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "verify_bezout(-240, 46, 2, 9, 47)",
        doc: "Independently replay caller-supplied certificate fields; corruption and resource bounds return Unknown and can never forge an accepted proof.",
    },
    equation_stat("expectation", 1, "expectation([1.0, 2.0, 3.0])", "Empirical expectation, identical to the bounded population mean."),
    equation_stat("E", 1, "E([1.0, 2.0, 3.0])", "Alias of expectation."),
    equation_stat("mean", 1, "mean([1.0, 2.0, 3.0])", "Population mean using scaled compensated accumulation."),
    equation_stat("variance", 1, "variance([1.0, 2.0, 3.0])", "Population variance with ddof=0 using a two-pass scaled centered moment."),
    equation_stat("Var", 1, "Var([1.0, 2.0, 3.0])", "Alias of population variance."),
    equation_stat("std", 1, "std([1.0, 2.0, 3.0])", "Population standard deviation with ddof=0."),
    equation_stat("covariance", 2, "covariance([1.0, 2.0], [2.0, 4.0])", "Population covariance with ddof=0 over equal-length samples."),
    equation_stat("Cov", 2, "Cov([1.0, 2.0], [2.0, 4.0])", "Alias of population covariance."),
    equation_stat("correlation", 2, "correlation([1.0, 2.0], [2.0, 4.0])", "Pearson population correlation; zero-variance samples fail typed."),
    equation_stat("Corr", 2, "Corr([1.0, 2.0], [2.0, 4.0])", "Alias of Pearson population correlation."),
    equation_stat("entropy", 1, "entropy([0.25, 0.75])", "Shannon entropy in nats over a strict probability simplex."),
    equation_stat("H", 1, "H([0.25, 0.75])", "Alias of Shannon entropy in nats."),
    equation_stat("cross_entropy", 2, "cross_entropy([0.25, 0.75], [0.5, 0.5])", "Cross entropy in nats under a strict finite-result simplex contract."),
    equation_stat("kl_divergence", 2, "kl_divergence([0.25, 0.75], [0.5, 0.5])", "Kullback-Leibler divergence in nats under a strict finite-result simplex contract."),
    equation_stat("D_KL", 2, "D_KL([0.25, 0.75], [0.5, 0.5])", "Alias of Kullback-Leibler divergence in nats."),
    equation_stat("js_divergence", 2, "js_divergence([0.25, 0.75], [0.5, 0.5])", "Symmetric Jensen-Shannon divergence in nats."),
    equation_stat("JS", 2, "JS([0.25, 0.75], [0.5, 0.5])", "Alias of Jensen-Shannon divergence in nats."),
    equation_convolution("convolution"),
    equation_convolution("convolve"),
    equation_cross_correlation("cross_correlation"),
    equation_cross_correlation("correlate"),
    equation_transform_unary("dft", COMPLEX_TRANSFORM_SIGNAL, "nonempty finite real/complex rank-1 signal of at most 16,384 points; direct work is capped at 4,194,304 terms", ReturnKind::ComplexAwareVector, "dft([1.0, 0.0, -1.0, 0.0])", "Deterministic forward discrete Fourier transform with the negative-exponent convention and no forward normalization."),
    equation_transform_unary("DFT", COMPLEX_TRANSFORM_SIGNAL, "same bounded signal contract as dft", ReturnKind::ComplexAwareVector, "DFT([1.0, 0.0, -1.0, 0.0])", "Uppercase alias of dft."),
    equation_transform_unary("fft", COMPLEX_TRANSFORM_SIGNAL, "nonempty finite real/complex rank-1 signal of at most 16,384 points; power-of-two inputs use radix-2 and other lengths use the bounded direct transform", ReturnKind::ComplexAwareVector, "fft([1.0, 0.0, -1.0, 0.0])", "Deterministic forward FFT with the DFT convention; arbitrary bounded lengths are accepted."),
    equation_transform_unary("FFT", COMPLEX_TRANSFORM_SIGNAL, "same bounded signal contract as fft", ReturnKind::ComplexAwareVector, "FFT([1.0, 0.0, -1.0, 0.0])", "Uppercase alias of fft."),
    equation_transform_unary("ifft", COMPLEX_TRANSFORM_SIGNAL, "nonempty finite real/complex rank-1 spectrum of at most 16,384 points under the same work ceilings as fft", ReturnKind::ComplexAwareVector, "ifft(fft([1.0, 2.0, 3.0, 4.0]))", "Inverse DFT/FFT using positive exponent and exact 1/n normalization."),
    equation_transform_unary("IFFT", COMPLEX_TRANSFORM_SIGNAL, "same bounded spectrum contract as ifft", ReturnKind::ComplexAwareVector, "IFFT(FFT([1.0, 2.0, 3.0, 4.0]))", "Uppercase alias of ifft."),
    equation_transform_unary("autocorrelation", COMPLEX_TRANSFORM_SIGNAL, "nonempty finite real/complex rank-1 signal whose direct n^2 work is at most 4,194,304 terms", ReturnKind::ComplexAwareVector, "autocorrelation([1.0, 2.0, 3.0])", "Full Hermitian autocorrelation in ascending lag order from -(n-1) through n-1."),
    equation_stft("stft"),
    equation_stft("STFT"),
    equation_transform_unary("hilbert_transform", REAL_TRANSFORM_SIGNAL, "nonempty finite-real rank-1 signal of at most 16,384 points under the fft work contract", ReturnKind::ComplexAwareVector, "hilbert_transform([1.0, 0.0, -1.0, 0.0])", "Analytic signal formed by the standard one-sided DFT multiplier; the real part reconstructs the input."),
    equation_wavelet(),
    equation_radon(),
    equation_normal("normal_pdf", "normal_pdf(1.0, 0.0, 1.0)", "Normal probability density; finite tail underflow returns canonical +0.0."),
    equation_normal("normal_logpdf", "normal_logpdf(1.0, 0.0, 1.0)", "Normal log-density computed directly without taking the logarithm of an underflowed density."),
    equation_normal("normal_cdf", "normal_cdf(1.0, 0.0, 1.0)", "Normal cumulative distribution with stable finite-tail evaluation and closed [0, 1] saturation."),
    equation_normal("normal_sf", "normal_sf(1.0, 0.0, 1.0)", "Normal survival function evaluated directly rather than as 1 - cdf, preserving upper-tail precision."),
    equation_normal("normal_logcdf", "normal_logcdf(1.0, 0.0, 1.0)", "Normal log-CDF evaluated directly with stable lower-tail precision."),
    equation_normal("normal_logsf", "normal_logsf(1.0, 0.0, 1.0)", "Normal log-survival evaluated directly with stable upper-tail precision."),
    equation_normal_inverse("normal_ppf", NORMAL_PPF_PARAMS, "finite real p, loc, and scale with 0 < p < 1 and scale > 0; scalar only; unrepresentable results fail typed", "normal_ppf(0.975, 0.0, 1.0)", "Normal quantile for a strict interior probability, with location and scale transformation."),
    equation_normal_inverse("normal_logppf", NORMAL_LOGPPF_PARAMS, "finite real log_p, loc, and scale with log_p < 0 and scale > 0; scalar only; unrepresentable results fail typed", "normal_logppf(-800.0, 0.0, 1.0)", "Normal quantile from a strict negative log-probability, preserving underflowed and near-one probabilities."),
    equation_distribution("normal_sample", &[("loc", ArgDomain::Number), ("scale", ArgDomain::Number), ("count", ArgDomain::Int), ("seed", ArgDomain::Int)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite loc, scale > 0, count in 1..=1,000,000, and a nonnegative 64-bit explicit seed", "normal_sample(0.0, 1.0, 4, 42)", "Deterministic explicit-seed Normal sampling via SplitMix64 and Box-Muller; no ambient entropy."),
    equation_distribution("normal_moments", &[("loc", ArgDomain::Number), ("scale", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite loc and scale > 0", "normal_moments(2.0, 3.0)", "Normal [mean, variance, skewness, excess_kurtosis]."),
    equation_distribution("normal_fit", &[("samples", ArgDomain::NumericIterable)], ReturnKind::Vector, ShapeBehavior::Reduction, "2..=1,000,000 finite real samples with positive MLE variance", "normal_fit([-1.0, 1.0])", "Bounded Normal maximum-likelihood [location, scale] fit using stable online moments."),
    equation_distribution("normal_log_likelihood", &[("samples", ArgDomain::NumericIterable), ("loc", ArgDomain::Number), ("scale", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 finite real samples, finite loc, and scale > 0", "normal_log_likelihood([-1.0, 1.0], 0.0, 1.0)", "Compensated finite Normal log-likelihood."),
    equation_distribution("bernoulli_pmf", &[("outcome", ArgDomain::Int), ("probability", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "exact integer outcome and finite 0 < probability < 1", "bernoulli_pmf(1, 0.25)", "Bernoulli probability mass, returning zero outside outcomes {0, 1}."),
    equation_distribution("bernoulli_cdf", &[("outcome", ArgDomain::Int), ("probability", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "exact integer outcome and finite 0 < probability < 1", "bernoulli_cdf(0, 0.25)", "Bernoulli cumulative distribution."),
    equation_distribution("bernoulli_ppf", &[("quantile", ArgDomain::Number), ("probability", ArgDomain::Number)], ReturnKind::ExactInt, ShapeBehavior::ScalarOnly, "finite strict-interior quantile and 0 < probability < 1", "bernoulli_ppf(0.8, 0.25)", "Bernoulli inverse cumulative distribution."),
    equation_distribution("bernoulli_sample", &[("probability", ArgDomain::Number), ("count", ArgDomain::Int), ("seed", ArgDomain::Int)], ReturnKind::IntList, ShapeBehavior::Constructor, "finite 0 < probability < 1, count in 1..=1,000,000, and a nonnegative 64-bit explicit seed", "bernoulli_sample(0.25, 4, 42)", "Deterministic explicit-seed Bernoulli samples."),
    equation_distribution("bernoulli_moments", &[("probability", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite 0 < probability < 1", "bernoulli_moments(0.25)", "Bernoulli [mean, variance, skewness, excess_kurtosis]."),
    equation_distribution("bernoulli_fit", &[("samples", ArgDomain::ExactIntIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 exact samples in {0, 1}", "bernoulli_fit([0, 1, 1, 0])", "Bernoulli maximum-likelihood probability fit."),
    equation_distribution("bernoulli_log_likelihood", &[("samples", ArgDomain::ExactIntIterable), ("probability", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 exact samples in {0, 1} and finite 0 < probability < 1", "bernoulli_log_likelihood([0, 1], 0.5)", "Finite Bernoulli log-likelihood."),
    equation_distribution("uniform_pdf", &[("value", ArgDomain::Number), ("low", ArgDomain::Number), ("high", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite value and finite high > low", "uniform_pdf(0.0, -1.0, 1.0)", "Continuous uniform density on the closed support."),
    equation_distribution("uniform_cdf", &[("value", ArgDomain::Number), ("low", ArgDomain::Number), ("high", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite value and finite high > low", "uniform_cdf(0.0, -1.0, 1.0)", "Continuous uniform cumulative distribution."),
    equation_distribution("uniform_ppf", &[("quantile", ArgDomain::Number), ("low", ArgDomain::Number), ("high", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite 0 < quantile < 1 and finite high > low", "uniform_ppf(0.75, -1.0, 1.0)", "Continuous uniform inverse cumulative distribution."),
    equation_distribution("uniform_sample", &[("low", ArgDomain::Number), ("high", ArgDomain::Number), ("count", ArgDomain::Int), ("seed", ArgDomain::Int)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite high > low, count in 1..=1,000,000, and a nonnegative 64-bit explicit seed", "uniform_sample(-1.0, 1.0, 4, 42)", "Deterministic explicit-seed continuous uniform samples."),
    equation_distribution("uniform_moments", &[("low", ArgDomain::Number), ("high", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite high > low", "uniform_moments(-1.0, 1.0)", "Continuous uniform [mean, variance, skewness, excess_kurtosis]."),
    equation_distribution("uniform_fit", &[("samples", ArgDomain::NumericIterable)], ReturnKind::Vector, ShapeBehavior::Reduction, "1..=1,000,000 finite real samples with distinct extrema", "uniform_fit([-2.0, 1.0, 4.0])", "Continuous uniform [low, high] maximum-likelihood support fit."),
    equation_distribution("uniform_log_likelihood", &[("samples", ArgDomain::NumericIterable), ("low", ArgDomain::Number), ("high", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 finite real samples all inside finite high > low", "uniform_log_likelihood([-1.0, 1.0], -2.0, 2.0)", "Finite continuous uniform log-likelihood; out-of-support samples fail typed."),
    equation_distribution("exponential_pdf", &[("value", ArgDomain::Number), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite value and finite rate > 0", "exponential_pdf(1.0, 2.0)", "Exponential density, zero below its support."),
    equation_distribution("exponential_cdf", &[("value", ArgDomain::Number), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite value and finite rate > 0", "exponential_cdf(1.0, 2.0)", "Stable exponential cumulative distribution."),
    equation_distribution("exponential_ppf", &[("quantile", ArgDomain::Number), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite 0 < quantile < 1 and finite rate > 0", "exponential_ppf(0.8, 2.0)", "Exponential inverse cumulative distribution using log1p."),
    equation_distribution("exponential_sample", &[("rate", ArgDomain::Number), ("count", ArgDomain::Int), ("seed", ArgDomain::Int)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite rate > 0, count in 1..=1,000,000, and a nonnegative 64-bit explicit seed", "exponential_sample(2.0, 4, 42)", "Deterministic explicit-seed exponential samples by inverse transform."),
    equation_distribution("exponential_moments", &[("rate", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite rate > 0", "exponential_moments(2.0)", "Exponential [mean, variance, skewness, excess_kurtosis]."),
    equation_distribution("exponential_fit", &[("samples", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 finite nonnegative samples with positive sum", "exponential_fit([0.25, 0.75])", "Exponential maximum-likelihood rate fit."),
    equation_distribution("exponential_log_likelihood", &[("samples", ArgDomain::NumericIterable), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 finite nonnegative samples and finite rate > 0", "exponential_log_likelihood([0.25, 0.75], 2.0)", "Compensated finite exponential log-likelihood."),
    equation_distribution("poisson_pmf", &[("outcome", ArgDomain::Int), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "exact integer outcome and finite 0 < rate <= 64", "poisson_pmf(4, 4.0)", "Poisson probability mass with log-gamma scaling; negative outcomes return zero."),
    equation_distribution("poisson_cdf", &[("outcome", ArgDomain::Int), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "exact integer outcome, finite 0 < rate <= 64, and at most 1,000,000 recurrence steps", "poisson_cdf(4, 4.0)", "Poisson cumulative distribution by bounded compensated recurrence."),
    equation_distribution("poisson_ppf", &[("quantile", ArgDomain::Number), ("rate", ArgDomain::Number)], ReturnKind::ExactInt, ShapeBehavior::ScalarOnly, "finite 0 < quantile < 1, finite 0 < rate <= 64, and at most 1,000,000 recurrence steps", "poisson_ppf(0.5, 4.0)", "Poisson inverse cumulative distribution by bounded recurrence."),
    equation_distribution("poisson_sample", &[("rate", ArgDomain::Number), ("count", ArgDomain::Int), ("seed", ArgDomain::Int)], ReturnKind::IntList, ShapeBehavior::Constructor, "finite 0 < rate <= 64, count in 1..=1,000,000, a nonnegative 64-bit explicit seed, and at most 32,000,000 draws", "poisson_sample(4.0, 4, 42)", "Deterministic explicit-seed Poisson samples using bounded Knuth draws."),
    equation_distribution("poisson_moments", &[("rate", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Constructor, "finite 0 < rate <= 64", "poisson_moments(4.0)", "Poisson [mean, variance, skewness, excess_kurtosis]."),
    equation_distribution("poisson_fit", &[("samples", ArgDomain::ExactIntIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 exact nonnegative samples", "poisson_fit([2, 4, 6])", "Poisson maximum-likelihood rate fit."),
    equation_distribution("poisson_log_likelihood", &[("samples", ArgDomain::ExactIntIterable), ("rate", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=1,000,000 exact nonnegative samples and finite 0 < rate <= 64", "poisson_log_likelihood([2, 4, 6], 4.0)", "Compensated finite Poisson log-likelihood."),
    equation_inference("linear_regression", &[("xs", ArgDomain::NumericIterable), ("ys", ArgDomain::NumericIterable)], "equal finite vectors of length 3..=1,000,000 with nonconstant xs; finite ordinary least-squares outputs", "linear_regression([1.0, 2.0, 3.0], [2.0, 4.0, 5.0])", "Simple ordinary least squares returning [slope, intercept, Pearson r, two-sided p-value, slope stderr, intercept stderr]."),
    equation_inference("pearson_test", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "equal finite vectors of length 3..=1,000,000 with positive variance on both sides", "pearson_test([1.0, 2.0, 3.0], [1.0, 2.0, 4.0])", "Pearson product-moment correlation and finite two-sided Student-t p-value."),
    equation_inference("spearman_test", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "equal finite vectors of length 3..=100,000 with nonconstant average-tie ranks", "spearman_test([1.0, 2.0, 2.0, 4.0], [4.0, 1.0, 2.0, 3.0])", "Spearman average-tie rank correlation with asymptotic two-sided p-value."),
    equation_inference("t_test_1samp", &[("samples", ArgDomain::NumericIterable), ("expected_mean", ArgDomain::Number)], "2..=1,000,000 finite samples with positive variance and a finite expected mean", "t_test_1samp([1.0, 2.0, 4.0], 2.0)", "One-sample Student t statistic, two-sided p-value, and degrees of freedom."),
    equation_inference("t_test_ind", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "two finite samples of length 2..=1,000,000 with positive combined Welch variance", "t_test_ind([1.0, 2.0, 3.0], [3.0, 4.0, 6.0])", "Welch independent-samples t statistic, two-sided p-value, and effective degrees of freedom."),
    equation_inference("t_test_rel", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "equal finite vectors of length 2..=1,000,000 with positive paired-difference variance", "t_test_rel([1.0, 2.0, 4.0], [1.5, 1.5, 2.0])", "Paired-samples t statistic, two-sided p-value, and degrees of freedom."),
    equation_inference("chi_square_test", &[("observed", ArgDomain::NumericIterable), ("expected", ArgDomain::NumericIterable)], "equal finite vectors of length 2..=1,000,000; observed >= 0, expected > 0, and totals equal within 64 eps", "chi_square_test([12.0, 18.0, 30.0], [15.0, 15.0, 30.0])", "Pearson chi-square goodness-of-fit statistic, survival probability, and degrees of freedom."),
    equation_inference("anova_oneway", &[("groups", ArgDomain::Any)], "a list or tuple of at least two nonempty finite-real groups, at most 1,000,000 total observations, positive within-group variance, and total observations > groups", "anova_oneway([[1.0, 2.0, 3.0], [3.0, 4.0, 6.0]])", "Classical one-way ANOVA F statistic, survival probability, numerator degrees of freedom, and denominator degrees of freedom."),
    equation_inference("mann_whitney_u", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "two nonempty finite samples with at most 100,000 combined sortable observations and positive tie-corrected variance", "mann_whitney_u([1.0, 2.0, 3.0], [3.0, 4.0, 6.0])", "Mann-Whitney U for the first sample with tie correction, continuity correction, and asymptotic two-sided p-value."),
    equation_inference("ks_normal_test", &[("samples", ArgDomain::NumericIterable), ("loc", ArgDomain::Number), ("scale", ArgDomain::Number)], "1..=100,000 finite sortable observations, finite loc, and finite scale > 0", "ks_normal_test([-1.0, 0.0, 1.0], 0.0, 1.0)", "One-sample Kolmogorov-Smirnov statistic against a Normal CDF with bounded asymptotic two-sided p-value."),
    NativeSignature {
        module: NativeModule::Equation,
        name: "ode",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "numerics",
        arity: Arity { min: 9, max: Some(9) },
        params: &[
            ("rhs", ArgDomain::Callable),
            ("t0", ArgDomain::Number),
            ("y0", ArgDomain::NumericIterable),
            ("t1", ArgDomain::Number),
            ("rtol", ArgDomain::Number),
            ("atol", ArgDomain::Number),
            ("max_steps", ArgDomain::Int),
            ("params", ArgDomain::NumericIterable),
            ("method", ArgDomain::StrictText),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "finite dense real state of dimension 1..=256, finite rtol > 0, atol >= 0, max_steps in 1..=1,000,000, finite real parameter vector of length 0..=64, and a final supported literal solver id (currently `rk45`)",
        returns: ReturnKind::OdeSolution,
        shape: ShapeBehavior::TimeEvolution,
        effects: &[],
        example: "ode(ode_rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")",
        doc: "Bounded ordinary-differential-equation solver selected by its final method argument; `rk45` uses adaptive Dormand-Prince 5(4) and returns (Approx(final_state), accepted_steps, rejected_steps). Parameter-vector items are appended to callback arguments after (t, y). Unsupported methods, stiffness, events, dense output, DAE, and PDE fail typed.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "linear_program",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 3, max: Some(4) },
        params: &[
            ("objective", ArgDomain::NumericIterable),
            ("coefficients", ArgDomain::Any),
            ("rhs", ArgDomain::NumericIterable),
            ("max_iterations", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "finite dense real standard form max c·x subject to A x <= b and x >= 0; 1..=64 variables, 1..=128 constraints, bounded tableau and 1..=100,000 iterations",
        returns: ReturnKind::LinearProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "linear_program([3.0, 2.0], [[1.0, 1.0], [1.0, 0.0], [0.0, 1.0]], [4.0, 2.0, 3.0])",
        doc: "Deterministic two-phase dense-real simplex with Bland pivots; returns Optimal, Infeasible, Unbounded, IterationLimit, or NumericalFailure plus optional incumbent and primal residual.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "lp",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 3, max: Some(4) },
        params: &[
            ("objective", ArgDomain::NumericIterable),
            ("coefficients", ArgDomain::Any),
            ("rhs", ArgDomain::NumericIterable),
            ("max_iterations", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "alias of linear_program over the same bounded finite dense-real standard form",
        returns: ReturnKind::LinearProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "lp([1.0], [[1.0]], [2.0])",
        doc: "Alias of linear_program with identical status, residual, bounds, and deterministic two-phase simplex semantics.",
    },
    // ---- equation-block dense linear algebra (never `math.<name>`) ----
    NativeSignature {
        module: NativeModule::Equation,
        name: "det",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty square dense real or complex matrix within the bounded pivoted-LU work profile",
        returns: ReturnKind::ComplexAwareScalar,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "det([[1.0, 2.0], [3.0, 4.0]])",
        doc: "Determinant via checked partial-pivot LU; singular matrices return numeric zero in the input domain.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "solve",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("matrix", ArgDomain::DenseMatrix), ("rhs", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-singular square dense real or complex matrix and equal-length vector; complex operands use the checked complex LU with the shared residual gate",
        returns: ReturnKind::ComplexAwareVector,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0])",
        doc: "Solve A x = b with checked LU, conditioning, and residual validation; any complex operand promotes the real side exactly and returns a complex vector.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "inv",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-singular square dense real or complex matrix within the bounded pivoted-LU work profile",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "inv([[4.0, 7.0], [2.0, 6.0]])",
        doc: "Checked dense real or complex matrix inverse with conditioning and residual validation.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "qr",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty dense real or complex matrix within the bounded Householder work profile",
        returns: ReturnKind::ComplexAwareMatrixPair,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "qr([[1.0, 0.0], [0.0, 2.0]])",
        doc: "Checked Householder QR returning (Q, R); complex inputs use phase-correct reflectors and conjugate orthogonality checks.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "lu",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty square dense real or complex matrix within the bounded checked partial-pivot LU work profile",
        returns: ReturnKind::ComplexAwareLu,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "lu([[2.0, 1.0], [1.0, 3.0]])",
        doc: "Checked partial-pivot LU returning (L, U, permutation) with P A = L U; real operands retain real matrices.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "cholesky",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty Hermitian positive-definite dense real or complex matrix within the bounded cubic work profile",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "cholesky([[4.0, 2.0], [2.0, 5.0]])",
        doc: "Lower-triangular Cholesky factor with Hermitian, positive-definite, and reconstruction checks.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "trace",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty square dense real or complex matrix",
        returns: ReturnKind::ComplexAwareScalar,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "trace([[1.0, 0.0], [0.0, 2.0]])",
        doc: "Checked diagonal sum preserving real or complex dtype.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "tr",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "alias of trace over the same finite non-empty square dense real or complex matrix domain",
        returns: ReturnKind::ComplexAwareScalar,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "tr([[1.0, 0.0], [0.0, 2.0]])",
        doc: "Alias of trace with identical checked diagonal-sum semantics.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "matrix_exp",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty square dense real or complex matrix; bounded scaling-and-squaring Taylor profile",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "matrix_exp([[0.0, 1.0], [-1.0, 0.0]])",
        doc: "Principal matrix exponential with aggregate work and convergence gates.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "matrix_sqrt",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-singular square dense real or complex matrix in the convergent bounded Denman-Beavers profile",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "matrix_sqrt([[4.0, 0.0], [0.0, 9.0]])",
        doc: "Principal matrix square root with iteration, aggregate-work, and reconstruction-residual gates.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "matrix_log",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-singular square dense real or complex matrix in the bounded principal-root and atanh-series profile",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "matrix_log([[1.0, 0.0], [0.0, 2.0]])",
        doc: "Principal matrix logarithm with bounded root reduction, aggregate work, and series convergence gates.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "svd",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex matrix; reduced outputs and bounded scale-normalized Hermitian Jacobi work",
        returns: ReturnKind::ComplexAwareSvdTriple,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "svd([[3.0, 0.0], [0.0, 2.0]])",
        doc: "Reduced real/complex singular-value decomposition returning (U, descending real singular values, Vh) with reconstruction and conjugate-orthogonality checks.",
    },
    equation_pseudoinverse("pseudoinverse"),
    equation_pseudoinverse("pinv"),
    equation_least_squares("least_squares"),
    equation_least_squares("lstsq"),
    equation_condition_number("condition_number"),
    equation_condition_number("cond"),
    NativeSignature {
        module: NativeModule::Equation,
        name: "rank",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex reduced-SVD domain; threshold s_max * max(rows, cols) * f64::EPSILON",
        returns: ReturnKind::ExactInt,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "rank([[1.0, 0.0], [0.0, 0.0]])",
        doc: "Scale-relative numerical matrix rank using the same real singular values as the checked real/complex SVD.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "eigh",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite Hermitian non-empty square dense real or complex matrix within the bounded real-symmetric Jacobi profile",
        returns: ReturnKind::ComplexAwareEigenPair,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "eigh([[2.0, 1.0], [1.0, 3.0]])",
        doc: "Symmetric/Hermitian eigendecomposition with ascending real eigenvalues, normalized eigenvectors, and reconstruction checks.",
    },
    // ---- equation-block dense complex products (never `math.<name>`) ----
    NativeSignature {
        module: NativeModule::Equation,
        name: "matmul",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("a", ArgDomain::DenseMatrix), ("b", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex matrices with agreeing inner dimensions; mixed operands promote the real side exactly; checked finite accumulation under exact element/work ceilings",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "matmul([[1.0, 2.0], [3.0, 4.0]], [[1.0, 0.0], [0.0, 1.0]])",
        doc: "Strict matrix-matrix product over dense real or complex operands; the result dtype follows the operands.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "matvec",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("a", ArgDomain::DenseMatrix), ("x", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex matrix and length-matching rank-1 vector; mixed operands promote the real side exactly; checked finite accumulation under exact work ceilings",
        returns: ReturnKind::ComplexAwareVector,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "matvec([[1.0, 0.0], [0.0, 2.0]], [3.0, 4.0])",
        doc: "Strict matrix-vector product over dense real or complex operands; the result dtype follows the operands.",
    },
    // ---- equation-block sparse linear algebra (never `math.<name>`) ----
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 5, max: Some(5) },
        params: &[
            ("rows", ArgDomain::Int),
            ("cols", ArgDomain::Int),
            ("row_indices", ArgDomain::ExactIntIterable),
            ("col_indices", ArgDomain::ExactIntIterable),
            ("values", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "COO triplets over a nonempty shape: in-bounds indices, finite f64 values, no duplicate coordinates, and exact shape/nnz ceilings; canonicalized to sorted CSR",
        returns: ReturnKind::SparseMatrixRecord,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "sparse(2, 2, [0, 1], [0, 1], [1.0, 2.0])",
        doc: "Validated CSR construction from COO triplets; duplicates are a typed ShapeError, never silently summed. Exits equations as a tagged inspectable record.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse.matmul",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("matrix", ArgDomain::SparseMatrix),
            ("operand", ArgDomain::Any),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "CSR times CSR, a dense real vector, or a dense real matrix under exact work, fill-in, and result-size ceilings; sparse products preserve canonical CSR",
        returns: ReturnKind::SparseProduct,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "sparse.matmul(sparse(2, 2, [0, 1], [0, 1], [1.0, 2.0]), [3.0, 4.0])",
        doc: "Checked sparse or sparse-dense product; sparse right operands preserve CSR storage.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse.solve",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("matrix", ArgDomain::SparseMatrix), ("rhs", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "square CSR system solved through pivoted sparse LU under explicit work and factor fill-in ceilings, with finite arithmetic and a backward-residual gate",
        returns: ReturnKind::Vector,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "sparse.solve(sparse(2, 2, [0, 1], [0, 1], [2.0, 4.0]), [2.0, 8.0])",
        doc: "Solve sparse A x = b through bounded sparse LU without densification.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse.transpose",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::SparseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "canonical CSR matrix under the public shape and nnz ceilings",
        returns: ReturnKind::SparseMatrixRecord,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "sparse.transpose(sparse(2, 3, [0, 1], [1, 2], [1.0, 2.0]))",
        doc: "Transpose a sparse matrix while preserving canonical CSR storage.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse.lstsq",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("matrix", ArgDomain::SparseMatrix), ("rhs", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite real CSR matrix and length-matching dense real right-hand side; normal equations, products, and solve remain sparse under work/fill ceilings",
        returns: ReturnKind::Vector,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "sparse.lstsq(sparse(3, 2, [0, 1, 2], [0, 1, 1], [1.0, 1.0, 1.0]), [1.0, 2.0, 2.0])",
        doc: "Bounded sparse normal-equation least squares with typed rank-deficiency.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse.lu",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::SparseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "square finite real CSR matrix under explicit pivot-search, elimination-work, and factor-fill ceilings",
        returns: ReturnKind::SparseLu,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "sparse.lu(sparse(2, 2, [0, 0, 1], [0, 1, 1], [2.0, 1.0, 3.0]))",
        doc: "Pivoted sparse LU returning canonical CSR L and U plus the row permutation.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "sparse.eigs",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "sparse_linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::SparseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "square finite real CSR matrix; bounded power iteration (1000 iterations, 1e-10 residual tolerance)",
        returns: ReturnKind::SparseEigen,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "sparse.eigs(sparse(2, 2, [0, 1], [0, 1], [3.0, 1.0]))",
        doc: "Dominant-magnitude sparse eigenpair with explicit residual, iteration count, and convergence flag.",
    },
    // ---- equation-block differential operators (never `math.<name>`) ----
    NativeSignature {
        module: NativeModule::Equation,
        name: "jvp",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "equation",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("target", ArgDomain::Any),
            ("tangent", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "scalar or flat vector target over >=1 sorted free real scalar variable; one-dimensional finite real tangent of exactly matching length (bounded forward work)",
        returns: ReturnKind::ScalarOrVector,
        shape: ShapeBehavior::Differential,
        effects: &[],
        example: "jvp([x^2, x * y], [1.0, -0.5])",
        doc: "Forward-mode Jacobian-vector product without materializing the Jacobian; variables are ordered lexicographically.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "vjp",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "equation",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("target", ArgDomain::Any),
            ("cotangent", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "scalar or flat-vector result over a user function's first real scalar/flat-vector argument, or sorted free real scalar variables; finite one-dimensional cotangent with exactly one lane per result (bounded dual-Jacobian contraction)",
        returns: ReturnKind::ScalarOrVector,
        shape: ShapeBehavior::Differential,
        effects: &[],
        example: "vjp([x^2, x * y], [0.5, -1.0])",
        doc: "Vector-Jacobian product. The bounded reference lane contracts the exact forward-dual Jacobian and does not allocate an unbounded reverse tape.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "wirtinger",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "equation",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("target", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "two real outputs [u,v] over exactly two real coordinates [x,y], interpreted as f(x+i*y)=u+i*v; finite differentiable path",
        returns: ReturnKind::ComplexAwareVector,
        shape: ShapeBehavior::Differential,
        effects: &[],
        example: "wirtinger([x^2 - y^2, 2*x*y])",
        doc: "Returns complex [∂f/∂z, ∂f/∂z̄]; a zero second lane is the explicit holomorphic criterion.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "jacobian",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "equation",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("target", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "vector-valued expression over free scalar variables (bounded seed/work)",
        returns: ReturnKind::Matrix,
        shape: ShapeBehavior::Differential,
        effects: &[],
        example: "jacobian([x^2, x * y])",
        doc: "Jacobian matrix ∂f_i/∂x_j via forward-mode dual numbers.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "hessian",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "equation",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("target", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "scalar expression with >= 1 free variable (bounded cubic work)",
        returns: ReturnKind::Matrix,
        shape: ShapeBehavior::Differential,
        effects: &[],
        example: "hessian(x^2 + y^2)",
        doc: "Hessian matrix via central differences of the exact dual gradient.",
    },
];

const fn equation_stat(
    name: &'static str,
    arity: usize,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "statistics",
        arity: Arity {
            min: arity,
            max: Some(arity),
        },
        params: if arity == 1 {
            &[("values", ArgDomain::NumericIterable)]
        } else {
            &[
                ("left", ArgDomain::NumericIterable),
                ("right", ArgDomain::NumericIterable),
            ]
        },
        keywords: KeywordPolicy::Rejected,
        domain: "1..=1,000,000 finite real values in flat lists, tuples, or rank-1 vectors; population statistics use ddof=0; information statistics require strict simplexes and return nats",
        returns: ReturnKind::Float,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example,
        doc,
    }
}

const fn equation_pseudoinverse(name: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex matrix; SVD cutoff s_max * max(rows, cols) * f64::EPSILON; output shape cols x rows; bounded derived work",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "pinv([[1.0, 0.0], [0.0, 2.0]])",
        doc: "Moore-Penrose pseudoinverse derived from the checked reduced real/complex SVD with the public rank cutoff.",
    }
}

const fn equation_least_squares(name: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("matrix", ArgDomain::DenseMatrix),
            ("rhs", ArgDomain::ComplexNumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex matrix and finite real or complex right-hand side of length rows; same SVD cutoff as rank/pinv; bounded derived work",
        returns: ReturnKind::ComplexAwareLeastSquares,
        shape: ShapeBehavior::Decomposition,
        effects: &[],
        example: "lstsq([[1.0], [1.0]], [1.0, 2.0])",
        doc: "Minimum-norm real/complex SVD least-squares result as (solution, residual norm, numerical rank, singular values), with an explicit residual.",
    }
}

const fn equation_condition_number(name: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("matrix", ArgDomain::DenseMatrix)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite nonempty rank-2 dense real or complex matrix; spectral 2-norm condition using the public SVD cutoff; numerically rank-deficient matrices return infinity",
        returns: ReturnKind::Float,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "cond([[1.0, 0.0], [0.0, 2.0]])",
        doc: "Spectral condition number from checked real/complex singular values; infinity explicitly represents numerical rank deficiency.",
    }
}

const fn equation_rounding(
    name: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "rounding",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params: &[("value", ArgDomain::Roundable)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite exact/float scalars, symbolic expressions, same-evaluation Approx evidence, recursively numeric list/tuple, rank-1/rank-2 dense-real Tensor, or Embedding coerced to rank-1 Tensor; at most 1,000,000 visited values and nesting depth 128; rank-0/higher-rank tensors, non-finite lanes, and non-numeric containers fail typed",
        returns: ReturnKind::Rounded,
        shape: ShapeBehavior::Elementwise,
        effects: &[],
        example,
        doc,
    }
}

const fn equation_convolution(name: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "transforms",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("left", ArgDomain::NumericIterable),
            ("right", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "two non-empty finite real lists, tuples, or rank-1 vectors whose full output has at most 1,000,000 elements and direct work at most 10,000,000 multiply-adds",
        returns: ReturnKind::Vector,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "convolve([1.0, 2.0], [3.0, 4.0])",
        doc: "Deterministic rank-1 full linear convolution with compensated accumulation and typed resource/nonfinite failures.",
    }
}

const fn equation_cross_correlation(name: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "transforms",
        arity: Arity { min: 2, max: Some(2) },
        params: &[
            ("left", ArgDomain::NumericIterable),
            ("right", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "two non-empty finite real lists, tuples, or rank-1 vectors whose full lag output has at most 1,000,000 elements and direct work at most 10,000,000 multiply-adds",
        returns: ReturnKind::Vector,
        shape: ShapeBehavior::Contraction,
        effects: &[],
        example: "correlate([1.0, 2.0, 3.0], [4.0, 5.0])",
        doc: "Deterministic rank-1 full cross-correlation in ascending lag order with compensated accumulation and typed resource/nonfinite failures.",
    }
}

const COMPLEX_TRANSFORM_SIGNAL: &[(&str, ArgDomain)] =
    &[("signal", ArgDomain::ComplexNumericIterable)];
const REAL_TRANSFORM_SIGNAL: &[(&str, ArgDomain)] = &[("signal", ArgDomain::NumericIterable)];

const fn equation_transform_unary(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    domain: &'static str,
    returns: ReturnKind,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "transforms",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns,
        shape: ShapeBehavior::Transform,
        effects: &[],
        example,
        doc,
    }
}

const fn equation_stft(name: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "transforms",
        arity: Arity {
            min: 3,
            max: Some(3),
        },
        params: &[
            ("signal", ArgDomain::ComplexNumericIterable),
            ("window_size", ArgDomain::Int),
            ("hop_size", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "nonempty finite real/complex rank-1 signal; 1 <= hop_size <= window_size <= signal length; complete frames only, periodic Hann window, at most 32,000,000 bounded transform-work units",
        returns: ReturnKind::ComplexAwareMatrix,
        shape: ShapeBehavior::Transform,
        effects: &[],
        example: "stft([1.0, 2.0, 3.0, 4.0], 2, 1)",
        doc: "Short-time Fourier transform returning a frame-by-frequency complex matrix with deterministic framing and no implicit padding.",
    }
}

const fn equation_wavelet() -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name: "wavelet",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "transforms",
        arity: Arity {
            min: 2,
            max: Some(2),
        },
        params: &[
            ("signal", ArgDomain::ComplexNumericIterable),
            ("levels", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "nonempty finite real/complex power-of-two rank-1 signal through 16,384 points; levels is in 1..=log2(length)",
        returns: ReturnKind::ComplexAwareVector,
        shape: ShapeBehavior::Transform,
        effects: &[],
        example: "wavelet([1.0, 1.0, -1.0, -1.0], 2)",
        doc: "Orthonormal Haar discrete wavelet transform with recursively packed approximation/detail coefficients.",
    }
}

const fn equation_radon() -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name: "radon_transform",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "transforms",
        arity: Arity {
            min: 2,
            max: Some(2),
        },
        params: &[
            ("image", ArgDomain::DenseRealMatrix),
            ("angles", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "nonempty finite rank-2 real image and 1..=720 finite angles in radians; detector count spans the odd diagonal and pixel/angle work is capped at 32,000,000",
        returns: ReturnKind::Matrix,
        shape: ShapeBehavior::Transform,
        effects: &[],
        example: "radon_transform([[1.0, 0.0], [0.0, 1.0]], [0.0, 1.5707963267948966])",
        doc: "Deterministic pixel-driven parallel-beam Radon transform using linear detector-bin splatting.",
    }
}

const fn equation_normal(
    name: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "distributions",
        arity: Arity { min: 3, max: Some(3) },
        params: &[
            ("x", ArgDomain::Number),
            ("loc", ArgDomain::Number),
            ("scale", ArgDomain::Number),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "finite real x and loc with finite scale > 0; scalar only; pdf may underflow to +0.0, cdf/sf may saturate within [0, 1], and unrepresentable results fail typed",
        returns: ReturnKind::Float,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example,
        doc,
    }
}

const NORMAL_PPF_PARAMS: &[(&str, ArgDomain)] = &[
    ("p", ArgDomain::Number),
    ("loc", ArgDomain::Number),
    ("scale", ArgDomain::Number),
];
const NORMAL_LOGPPF_PARAMS: &[(&str, ArgDomain)] = &[
    ("log_p", ArgDomain::Number),
    ("loc", ArgDomain::Number),
    ("scale", ArgDomain::Number),
];

const fn equation_normal_inverse(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    domain: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "distributions",
        arity: Arity {
            min: 3,
            max: Some(3),
        },
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns: ReturnKind::Float,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example,
        doc,
    }
}

const fn equation_distribution(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    returns: ReturnKind,
    shape: ShapeBehavior,
    domain: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "distributions",
        arity: Arity {
            min: params.len(),
            max: Some(params.len()),
        },
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns,
        shape,
        effects: &[],
        example,
        doc,
    }
}

const fn equation_inference(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    domain: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "inference",
        arity: Arity {
            min: params.len(),
            max: Some(params.len()),
        },
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns: ReturnKind::Vector,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for the unary elementwise family.
const fn unary(
    name: &'static str,
    domain: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Math,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "unary",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params: NUMBER_OR_TENSOR_X,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns: ReturnKind::MatchInput,
        shape: ShapeBehavior::Elementwise,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for the binary elementwise family.
const fn binary(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    domain: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Math,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "binary",
        arity: Arity {
            min: 2,
            max: Some(2),
        },
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns: ReturnKind::MatchInput,
        shape: ShapeBehavior::ElementwiseBinary,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for the integer rounding family.
const fn rounding(name: &'static str, example: &'static str, doc: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Math,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "rounding",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params: NUMBER_OR_TENSOR_X,
        keywords: KeywordPolicy::Rejected,
        domain: "finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)",
        returns: ReturnKind::IntOrTensor,
        shape: ShapeBehavior::Elementwise,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for tensor constructors/contractions.
const fn tensor_op(
    module: NativeModule,
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    arity: Arity,
    domain: &'static str,
    returns: ReturnKind,
    shape: ShapeBehavior,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity,
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns,
        shape,
        effects: &[],
        example,
        doc,
    }
}

const fn sparse_runtime(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    arity: Arity,
    domain: &'static str,
    returns: ReturnKind,
    shape: ShapeBehavior,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Builtin,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "sparse_linalg",
        arity,
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns,
        shape,
        effects: &[],
        example,
        doc,
    }
}

const fn tensor_transform(
    name: &'static str,
    arity: Arity,
    params: &'static [(&'static str, ArgDomain)],
    keywords: KeywordPolicy,
    domain: &'static str,
    returns: ReturnKind,
    shape: ShapeBehavior,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Builtin,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "tensor",
        arity,
        params,
        keywords,
        domain,
        returns,
        shape,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for `math.` constants.
const fn constant(name: &'static str, example: &'static str, doc: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Math,
        name,
        kind: MemberKind::Constant,
        availability: Availability::Runtime,
        family: "constant",
        arity: Arity {
            min: 0,
            max: Some(0),
        },
        params: &[],
        keywords: KeywordPolicy::Rejected,
        domain: "attribute read; not callable",
        returns: ReturnKind::Float,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for the exact rational constructors.
const fn rational_ctor(name: &'static str, example: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Builtin,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "rational",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("value", ArgDomain::Number), ("denominator", ArgDomain::Int)],
        keywords: KeywordPolicy::Rejected,
        domain: "one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator",
        returns: ReturnKind::Rational,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example,
        doc: "Exact rational constructor: canonical coprime form, positive denominator.",
    }
}

const fn domain_builtin(
    name: &'static str,
    arity: Arity,
    params: &'static [(&'static str, ArgDomain)],
    domain: &'static str,
    returns: ReturnKind,
    shape: ShapeBehavior,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Builtin,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity,
        params,
        keywords: KeywordPolicy::Rejected,
        domain,
        returns,
        shape,
        effects: &[],
        example,
        doc,
    }
}

const fn finite_builtin(
    name: &'static str,
    arity: Arity,
    params: &'static [(&'static str, ArgDomain)],
    returns: ReturnKind,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Builtin,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "sets_logic",
        arity,
        params,
        keywords: KeywordPolicy::Rejected,
        domain: "explicit immutable finite sets, at most 4096 output elements; no tensor coercion",
        returns,
        shape: ShapeBehavior::SetLogic,
        effects: &[],
        example,
        doc,
    }
}

const fn truth_builtin(
    name: &'static str,
    arity: Arity,
    params: &'static [(&'static str, ArgDomain)],
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Builtin,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "sets_logic",
        arity,
        params,
        keywords: KeywordPolicy::Rejected,
        domain:
            "bool or explicit Truth; Unknown retains its reason and has no implicit bool conversion",
        returns: ReturnKind::Truth,
        shape: ShapeBehavior::SetLogic,
        effects: &[],
        example,
        doc,
    }
}

const fn finite_quantifier(
    name: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    finite_builtin(
        name,
        Arity {
            min: 2,
            max: Some(2),
        },
        &[
            ("domain", ArgDomain::FiniteSet),
            ("predicate", ArgDomain::Callable),
        ],
        ReturnKind::Truth,
        example,
        doc,
    )
}

/// Every registered signature.
pub fn all() -> &'static [NativeSignature] {
    NATIVE_SIGNATURES
}

/// Signatures in one namespace.
pub fn members(module: NativeModule) -> impl Iterator<Item = &'static NativeSignature> {
    NATIVE_SIGNATURES
        .iter()
        .filter(move |signature| signature.module == module)
}

/// The `math.` member with this name, if registered.
pub fn math_member(name: &str) -> Option<&'static NativeSignature> {
    members(NativeModule::Math).find(|signature| signature.name == name)
}

/// The `lean.` adapter member with this name, if registered.
pub fn lean_member(name: &str) -> Option<&'static NativeSignature> {
    members(NativeModule::Lean).find(|signature| signature.name == name)
}

/// The `latex.` renderer member with this name, if registered.
pub fn latex_member(name: &str) -> Option<&'static NativeSignature> {
    members(NativeModule::Latex).find(|signature| signature.name == name)
}

/// The `python.` bridge member with this name, if registered.
pub fn python_member(name: &str) -> Option<&'static NativeSignature> {
    members(NativeModule::Python).find(|signature| signature.name == name)
}

/// The free-builtin member with this name, if registered.
pub fn builtin_member(name: &str) -> Option<&'static NativeSignature> {
    members(NativeModule::Builtin).find(|signature| signature.name == name)
}

/// The equation-block operator with this name, if registered.
pub fn equation_member(name: &str) -> Option<&'static NativeSignature> {
    members(NativeModule::Equation).find(|signature| signature.name == name)
}

/// Nearest registered `math.` member within Levenshtein distance 2 (fix-it
/// suggestions for typos like `math.tna`).
pub fn suggest_math_member(name: &str) -> Option<&'static str> {
    members(NativeModule::Math)
        .filter_map(|signature| {
            bounded_edit_distance(name, signature.name, 2).map(|d| (d, signature.name))
        })
        .min_by_key(|(distance, _)| *distance)
        .map(|(_, suggestion)| suggestion)
}

/// Levenshtein distance, `None` when it exceeds `cap` (names are short; both
/// inputs are truncated at 64 bytes so the loop is bounded).
fn bounded_edit_distance(a: &str, b: &str, cap: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().take(64).collect();
    let b: Vec<char> = b.chars().take(64).collect();
    if a.len().abs_diff(b.len()) > cap {
        return None;
    }
    let mut previous: Vec<usize> = (0..=b.len()).collect();
    let mut current = vec![0usize; b.len() + 1];
    for (row, ca) in a.iter().enumerate() {
        current[0] = row + 1;
        let mut row_min = current[0];
        for (col, cb) in b.iter().enumerate() {
            let substitution = previous[col] + usize::from(ca != cb);
            current[col + 1] = substitution
                .min(previous[col + 1] + 1)
                .min(current[col] + 1);
            row_min = row_min.min(current[col + 1]);
        }
        if row_min > cap {
            return None;
        }
        std::mem::swap(&mut previous, &mut current);
    }
    (previous[b.len()] <= cap).then_some(previous[b.len()])
}

/// Every name the ordinary runtime dispatches under the `math.` namespace,
/// with its dispatch family — enumerated from the REAL dispatch tables in
/// `prelude.rs`/`calls.rs`, so the consistency test can prove the registry
/// covers the implementation (and vice versa).
pub fn runtime_math_dispatch_names() -> Vec<(&'static str, &'static str)> {
    let mut names: Vec<(&'static str, &'static str)> = Vec::new();
    names.extend(
        crate::prelude::UNARY_MATH_KERNELS
            .iter()
            .map(|(name, _)| (*name, "unary")),
    );
    names.extend(
        crate::prelude::BINARY_MATH_KERNELS
            .iter()
            .map(|(name, _)| (*name, "binary")),
    );
    names.extend(
        crate::prelude::INTEGER_MATH_NAMES
            .iter()
            .map(|name| (*name, "integer")),
    );
    names.extend(
        crate::prelude::INTEGER_ROUND_NAMES
            .iter()
            .map(|name| (*name, "rounding")),
    );
    names.extend(
        crate::prelude::MATH_TENSOR_FORWARD_NAMES
            .iter()
            .map(|name| (*name, "tensor")),
    );
    names.extend(
        crate::prelude::MATH_CONSTANTS
            .iter()
            .map(|(name, _)| (*name, "constant")),
    );
    names
}

/// The exact-rational constructor spellings the runtime dispatches.
pub fn runtime_rational_constructor_names() -> &'static [&'static str] {
    crate::prelude::RATIONAL_CONSTRUCTOR_NAMES
}

/// Whether the ambient prelude registers this free-builtin name (so every
/// `NativeModule::Builtin` row provably names a real builtin).
pub fn is_free_builtin_name(name: &str) -> bool {
    crate::prelude::is_prelude_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_unique_per_namespace() {
        let mut seen = std::collections::BTreeSet::new();
        for signature in all() {
            assert!(
                seen.insert((signature.module.label(), signature.name)),
                "duplicate row {}",
                signature.qualified_name()
            );
        }
    }

    #[test]
    fn rows_are_internally_consistent() {
        for signature in all() {
            let name = signature.qualified_name();
            assert!(!signature.doc.is_empty(), "{name}: empty doc");
            assert!(!signature.domain.is_empty(), "{name}: empty domain");
            assert!(
                !signature.example.is_empty(),
                "{name}: missing canonical example"
            );
            if let Some(max) = signature.arity.max {
                assert!(signature.arity.min <= max, "{name}: min > max");
                assert!(
                    signature.params.len() == max,
                    "{name}: {} params for max arity {max}",
                    signature.params.len()
                );
            } else {
                assert!(
                    !signature.params.is_empty(),
                    "{name}: variadic row needs a trailing parameter"
                );
            }
            match signature.kind {
                MemberKind::Constant => {
                    assert_eq!(signature.arity.max, Some(0), "{name}: callable constant");
                }
                MemberKind::Function => {
                    assert!(
                        signature.arity.max != Some(0),
                        "{name}: zero-arity function"
                    );
                }
            }
            if signature.availability == Availability::EquationOnly {
                assert_eq!(
                    signature.module,
                    NativeModule::Equation,
                    "{name}: equation-only rows live in the equation namespace"
                );
            }
        }
    }

    #[test]
    fn signatures_render_stably() {
        assert_eq!(
            math_member("atan2").unwrap().signature(),
            "math.atan2(y, x) -> float | Tensor"
        );
        assert_eq!(
            math_member("log").unwrap().signature(),
            "math.log(x, base?) -> float | Tensor"
        );
        assert_eq!(
            math_member("gcd").unwrap().signature(),
            "math.gcd(values...) -> int"
        );
        assert_eq!(math_member("pi").unwrap().signature(), "math.pi: float");
        assert_eq!(
            builtin_member("QQ").unwrap().signature(),
            "QQ(value, denominator?) -> rational"
        );
        assert_eq!(
            builtin_member("modint").unwrap().signature(),
            "modint(value, modulus) -> modint"
        );
        assert_eq!(
            builtin_member("Modular").unwrap().signature(),
            "Modular(value, modulus) -> modint"
        );
        assert_eq!(
            equation_member("jacobian").unwrap().signature(),
            "jacobian(target) -> Matrix"
        );
        assert_eq!(
            equation_member("jvp").unwrap().signature(),
            "jvp(target, tangent) -> float | Vec"
        );
        assert_eq!(
            equation_member("solve").unwrap().signature(),
            "solve(matrix, rhs) -> Vec[float | complex]"
        );
        assert_eq!(
            equation_member("qr").unwrap().signature(),
            "qr(matrix) -> tuple[Matrix[float | complex], Matrix[float | complex]]"
        );
        assert_eq!(
            equation_member("eigh").unwrap().signature(),
            "eigh(matrix) -> tuple[Vec[float], Matrix[float | complex]]"
        );
        assert_eq!(
            equation_member("ode").unwrap().signature(),
            "ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]"
        );
        assert_eq!(
            equation_member("linear_program").unwrap().signature(),
            "linear_program(objective, coefficients, rhs, max_iterations?) -> LinearProgramResult"
        );
        assert_eq!(
            equation_member("lp").unwrap().signature(),
            "lp(objective, coefficients, rhs, max_iterations?) -> LinearProgramResult"
        );
        assert_eq!(
            equation_member("crt").unwrap().signature(),
            "crt(moduli, residues) -> tuple[int, int]"
        );
        assert_eq!(
            equation_member("mod_inverse").unwrap().signature(),
            "mod_inverse(value, modulus) -> int"
        );
        assert_eq!(
            equation_member("totient").unwrap().signature(),
            "totient(value) -> int"
        );
        assert_eq!(
            equation_member("next_prime").unwrap().signature(),
            "next_prime(value) -> int"
        );
        assert_eq!(
            equation_member("prev_prime").unwrap().signature(),
            "prev_prime(value) -> int"
        );
        assert_eq!(
            equation_member("divisors").unwrap().signature(),
            "divisors(value) -> list[int]"
        );
        assert_eq!(
            equation_member("divisor_count").unwrap().signature(),
            "divisor_count(value) -> int"
        );
        assert_eq!(
            equation_member("mobius").unwrap().signature(),
            "mobius(value) -> int"
        );
        assert_eq!(
            equation_member("prime_nth").unwrap().signature(),
            "prime_nth(index) -> int"
        );
        assert_eq!(
            equation_member("prime").unwrap().signature(),
            "prime(index) -> int"
        );
        assert_eq!(
            equation_member("prime_count").unwrap().signature(),
            "prime_count(value) -> int"
        );
        assert_eq!(
            equation_member("primepi").unwrap().signature(),
            "primepi(value) -> int"
        );
        assert_eq!(
            equation_member("interpolate").unwrap().signature(),
            "interpolate(xs, ys, x) -> int | rational | float"
        );
        assert_eq!(
            equation_member("polynomial_interpolate")
                .unwrap()
                .signature(),
            "polynomial_interpolate(xs, ys) -> list[int | rational | float]"
        );
        assert_eq!(
            equation_member("prove_bezout").unwrap().signature(),
            "prove_bezout(left, right) -> ProofResult"
        );
        assert_eq!(
            equation_member("verify_bezout").unwrap().signature(),
            "verify_bezout(left, right, gcd, left_coefficient, right_coefficient) -> ProofResult"
        );
        assert_eq!(
            lean_member("check").unwrap().signature(),
            "lean.check(source) -> LeanCheckResult"
        );
        assert_eq!(
            lean_member("is_verified").unwrap().signature(),
            "lean.is_verified(evidence) -> bool"
        );
        assert_eq!(
            latex_member("render").unwrap().signature(),
            "latex.render(source) -> str"
        );
        assert_eq!(
            latex_member("of").unwrap().signature(),
            "latex.of(value) -> str"
        );
    }

    #[test]
    fn equation_linalg_registry_is_complete() {
        let names: std::collections::BTreeSet<_> = all()
            .iter()
            .filter(|signature| signature.family == "linalg")
            .map(|signature| signature.name)
            .collect();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "cholesky",
                "cond",
                "condition_number",
                "det",
                "eigh",
                "inv",
                "least_squares",
                "lstsq",
                "lu",
                "matmul",
                "matrix_exp",
                "matrix_log",
                "matrix_sqrt",
                "matvec",
                "pinv",
                "pseudoinverse",
                "qr",
                "rank",
                "solve",
                "svd",
                "tr",
                "trace",
            ])
        );
    }

    #[test]
    fn equation_sparse_linalg_registry_is_complete() {
        let names: std::collections::BTreeSet<_> = all()
            .iter()
            .filter(|signature| signature.family == "sparse_linalg")
            .map(|signature| signature.name)
            .collect();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "sparse",
                "sparse.eigs",
                "sparse.lstsq",
                "sparse.lu",
                "sparse.matmul",
                "sparse.solve",
                "sparse.transpose",
                "sparse_eigs",
                "sparse_lstsq",
                "sparse_lu",
                "sparse_matmul",
                "sparse_solve",
                "sparse_transpose",
            ])
        );
        assert_eq!(
            equation_member("sparse").unwrap().signature(),
            "sparse(rows, cols, row_indices, col_indices, values) -> SparseMatrix"
        );
        assert_eq!(
            equation_member("sparse.matmul").unwrap().signature(),
            "sparse.matmul(matrix, operand) -> SparseMatrix | Vec | Matrix"
        );
        assert_eq!(
            equation_member("sparse.solve").unwrap().signature(),
            "sparse.solve(matrix, rhs) -> Vec"
        );
        assert!(equation_member("sparse.solve")
            .unwrap()
            .domain
            .contains("pivoted sparse LU"));
        assert_eq!(
            builtin_member("sparse_eigs").unwrap().signature(),
            "sparse_eigs(matrix, iterations?, tolerance?) -> tuple[float, Vec, float, int, bool]"
        );
    }

    #[test]
    fn equation_dense_complex_linalg_rows_document_complex_support() {
        for name in ["matmul", "matvec", "solve"] {
            let signature = equation_member(name).unwrap();
            assert_eq!(signature.family, "linalg");
            assert!(
                signature.domain.contains("complex"),
                "`{name}` domain must state its complex lane: {}",
                signature.domain
            );
        }
        assert_eq!(
            equation_member("matmul").unwrap().signature(),
            "matmul(a, b) -> Matrix[float | complex]"
        );
        assert_eq!(
            equation_member("matvec").unwrap().signature(),
            "matvec(a, x) -> Vec[float | complex]"
        );
        assert_eq!(
            equation_member("solve").unwrap().signature(),
            "solve(matrix, rhs) -> Vec[float | complex]"
        );
    }

    #[test]
    fn equation_complex_decomposition_rows_are_typed_and_documented() {
        for name in [
            "det",
            "trace",
            "inv",
            "qr",
            "lu",
            "cholesky",
            "svd",
            "eigh",
            "rank",
            "pinv",
            "cond",
            "lstsq",
            "matrix_exp",
            "matrix_sqrt",
            "matrix_log",
        ] {
            let signature = equation_member(name).unwrap();
            assert!(
                signature.domain.contains("complex"),
                "`{name}` domain must state its complex lane: {}",
                signature.domain
            );
        }
        assert_eq!(
            equation_member("lu").unwrap().signature(),
            "lu(matrix) -> tuple[Matrix[float | complex], Matrix[float | complex], list[int]]"
        );
        assert_eq!(
            equation_member("cholesky").unwrap().signature(),
            "cholesky(matrix) -> Matrix[float | complex]"
        );
        assert_eq!(
            equation_member("svd").unwrap().signature(),
            "svd(matrix) -> tuple[Matrix[float | complex], Vec[float], Matrix[float | complex]]"
        );
        assert_eq!(
            equation_member("eigh").unwrap().signature(),
            "eigh(matrix) -> tuple[Vec[float], Matrix[float | complex]]"
        );
        assert_eq!(
            equation_member("pinv").unwrap().signature(),
            "pinv(matrix) -> Matrix[float | complex]"
        );
        assert_eq!(
            equation_member("lstsq").unwrap().signature(),
            "lstsq(matrix, rhs) -> tuple[Vec[float | complex], float, int, Vec[float]]"
        );
    }

    #[test]
    fn equation_optimization_registry_is_complete() {
        let names: std::collections::BTreeSet<_> = all()
            .iter()
            .filter(|signature| signature.family == "optimization")
            .map(|signature| signature.name)
            .collect();
        assert_eq!(
            names,
            std::collections::BTreeSet::from(["linear_program", "lp"])
        );
    }

    #[test]
    fn equation_number_theory_registry_is_complete() {
        let names = all()
            .iter()
            .filter(|signature| signature.family == "number_theory")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            NUMBER_THEORY_EQUATION_NAMES.iter().copied().collect()
        );
        for name in ["crt", "chinese_remainder"] {
            let signature = equation_member(name).unwrap();
            assert_eq!(signature.param_domain(0), ArgDomain::ExactIntIterable);
            assert_eq!(signature.param_domain(1), ArgDomain::ExactIntIterable);
        }
    }

    #[test]
    fn equation_interpolation_registry_is_complete() {
        let names = all()
            .iter()
            .filter(|signature| signature.family == "interpolation")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            INTERPOLATION_EQUATION_NAMES.iter().copied().collect()
        );
        for name in INTERPOLATION_EQUATION_NAMES {
            let signature = equation_member(name).unwrap();
            assert_eq!(signature.param_domain(0), ArgDomain::NumericIterable);
            assert_eq!(signature.param_domain(1), ArgDomain::NumericIterable);
        }
        assert_eq!(
            equation_member("interpolate").unwrap().param_domain(2),
            ArgDomain::Number
        );
    }

    #[test]
    fn equation_rounding_registry_is_complete() {
        let names = all()
            .iter()
            .filter(|signature| {
                signature.module == NativeModule::Equation && signature.family == "rounding"
            })
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names, ROUNDING_EQUATION_NAMES.iter().copied().collect());
        for name in names {
            let signature = equation_member(name).unwrap();
            assert_eq!(signature.param_domain(0), ArgDomain::Roundable);
            assert_eq!(signature.returns, ReturnKind::Rounded);
            assert_eq!(signature.shape, ShapeBehavior::Elementwise);
            assert_eq!(
                signature.signature(),
                format!(
                    "{name}(value) -> int | rational | float | list | tuple | Tensor | Sym | Approx"
                )
            );
        }
    }

    #[test]
    fn equation_statistics_registry_is_complete() {
        let names = all()
            .iter()
            .filter(|signature| signature.family == "statistics")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(names, STATISTICS_EQUATION_NAMES.iter().copied().collect());
        assert_eq!(
            equation_member("js_divergence").unwrap().signature(),
            "js_divergence(left, right) -> float"
        );
    }

    #[test]
    fn equation_transform_registry_is_complete() {
        let names = all()
            .iter()
            .filter(|signature| signature.family == "transforms")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "DFT",
                "FFT",
                "IFFT",
                "STFT",
                "autocorrelation",
                "convolution",
                "convolve",
                "correlate",
                "cross_correlation",
                "dft",
                "fft",
                "hilbert_transform",
                "ifft",
                "radon_transform",
                "stft",
                "wavelet",
            ])
        );
        assert_eq!(
            equation_member("fft").unwrap().signature(),
            "fft(signal) -> Vec[float | complex]"
        );
        assert_eq!(
            equation_member("stft").unwrap().signature(),
            "stft(signal, window_size, hop_size) -> Matrix[float | complex]"
        );
        assert_eq!(
            equation_member("wavelet").unwrap().signature(),
            "wavelet(signal, levels) -> Vec[float | complex]"
        );
        assert_eq!(
            equation_member("radon_transform").unwrap().signature(),
            "radon_transform(image, angles) -> Matrix"
        );
        assert_eq!(
            equation_member("convolve").unwrap().signature(),
            "convolve(left, right) -> Vec"
        );
        assert_eq!(
            equation_member("cross_correlation").unwrap().signature(),
            "cross_correlation(left, right) -> Vec"
        );
        assert_eq!(
            equation_member("correlate").unwrap().signature(),
            "correlate(left, right) -> Vec"
        );
    }

    #[test]
    fn equation_distribution_registry_is_complete() {
        let names = all()
            .iter()
            .filter(|signature| signature.family == "distributions")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "bernoulli_cdf",
                "bernoulli_fit",
                "bernoulli_log_likelihood",
                "bernoulli_moments",
                "bernoulli_pmf",
                "bernoulli_ppf",
                "bernoulli_sample",
                "exponential_cdf",
                "exponential_fit",
                "exponential_log_likelihood",
                "exponential_moments",
                "exponential_pdf",
                "exponential_ppf",
                "exponential_sample",
                "normal_cdf",
                "normal_fit",
                "normal_log_likelihood",
                "normal_logcdf",
                "normal_logpdf",
                "normal_logppf",
                "normal_logsf",
                "normal_moments",
                "normal_pdf",
                "normal_ppf",
                "normal_sample",
                "normal_sf",
                "poisson_cdf",
                "poisson_fit",
                "poisson_log_likelihood",
                "poisson_moments",
                "poisson_pmf",
                "poisson_ppf",
                "poisson_sample",
                "uniform_cdf",
                "uniform_fit",
                "uniform_log_likelihood",
                "uniform_moments",
                "uniform_pdf",
                "uniform_ppf",
                "uniform_sample",
            ])
        );
        for signature in all()
            .iter()
            .filter(|signature| signature.family == "distributions")
        {
            assert_eq!(signature.keywords, KeywordPolicy::Rejected);
            assert_eq!(signature.availability, Availability::EquationOnly);
            assert!(signature.effects.is_empty());
        }
        assert_eq!(
            equation_member("normal_sample").unwrap().signature(),
            "normal_sample(loc, scale, count, seed) -> Vec"
        );
        assert_eq!(
            equation_member("bernoulli_sample").unwrap().signature(),
            "bernoulli_sample(probability, count, seed) -> list[int]"
        );
        assert_eq!(
            equation_member("uniform_fit").unwrap().signature(),
            "uniform_fit(samples) -> Vec"
        );
        assert_eq!(
            equation_member("poisson_ppf").unwrap().signature(),
            "poisson_ppf(quantile, rate) -> int"
        );
        for name in [
            "normal_pdf",
            "normal_logpdf",
            "normal_cdf",
            "normal_sf",
            "normal_logcdf",
            "normal_logsf",
            "normal_ppf",
            "normal_logppf",
        ] {
            let signature = equation_member(name).unwrap();
            assert_eq!(
                signature.arity,
                Arity {
                    min: 3,
                    max: Some(3)
                }
            );
            assert_eq!(signature.returns, ReturnKind::Float);
            assert_eq!(signature.shape, ShapeBehavior::ScalarOnly);
        }
    }

    #[test]
    fn suggestions_catch_close_typos_only() {
        assert_eq!(suggest_math_member("tna"), Some("tan"));
        assert_eq!(suggest_math_member("sqte"), Some("sqrt"));
        assert_eq!(suggest_math_member("factorail"), Some("factorial"));
        assert_eq!(suggest_math_member("frobnicate"), None);
    }

    #[test]
    fn arity_phrases_match_runtime_wording() {
        assert_eq!(
            math_member("sin").unwrap().arity_phrase(),
            "exactly one argument"
        );
        assert_eq!(
            math_member("atan2").unwrap().arity_phrase(),
            "exactly two arguments"
        );
        assert_eq!(
            math_member("perm").unwrap().arity_phrase(),
            "one or two arguments"
        );
        assert_eq!(
            math_member("gcd").unwrap().arity_phrase(),
            "any number of arguments"
        );
    }
}
