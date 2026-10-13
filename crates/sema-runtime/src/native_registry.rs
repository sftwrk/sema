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
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum NativeModule {
    /// The `import math` stdlib namespace: `math.<name>`.
    Math,
    /// The governed external Lean adapter: `lean.<name>`.
    Lean,
    /// The governed external SMT decision adapter: `smt.<name>`.
    Smt,
    /// The bounded external symbolic-computation adapter: `cas.<name>`.
    Cas,
    /// The bounded console LaTeX renderer: `latex.<name>`.
    Latex,
    /// Governed persistent-worker Python bridge: `python.<name>`.
    Python,
    /// Ambient free builtin (no import): `<name>(...)`.
    Builtin,
    /// Equation-block construct (`equation:` items): `<name>(...)` inside the
    /// math sublanguage only — never ordinary runtime call dispatch.
    Equation,
    /// Effect/stdlib namespace, including its trailing dot (for example `fs.`).
    Namespace(&'static str),
    /// Native receiver family, including its trailing dot.
    Receiver(&'static str),
}

impl NativeModule {
    /// Source prefix a caller writes before the member name.
    pub fn prefix(self) -> &'static str {
        match self {
            NativeModule::Math => "math.",
            NativeModule::Lean => "lean.",
            NativeModule::Smt => "smt.",
            NativeModule::Cas => "cas.",
            NativeModule::Latex => "latex.",
            NativeModule::Python => "python.",
            NativeModule::Namespace(prefix) | NativeModule::Receiver(prefix) => prefix,
            NativeModule::Builtin | NativeModule::Equation => "",
        }
    }

    /// Stable label for docs/reports.
    pub fn label(self) -> &'static str {
        match self {
            NativeModule::Math => "math",
            NativeModule::Lean => "lean",
            NativeModule::Smt => "smt",
            NativeModule::Cas => "cas",
            NativeModule::Latex => "latex",
            NativeModule::Python => "python",
            NativeModule::Namespace(prefix) | NativeModule::Receiver(prefix) => {
                prefix.trim_end_matches('.')
            }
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
    /// Explicit aliases for logical slots. Slots below the positional maximum
    /// bind positional parameters; higher slots group keyword-only synonyms.
    Bound {
        allowed: &'static [&'static str],
        slots: &'static [(&'static str, usize)],
        required: &'static [&'static str],
    },
    /// Physics accepted names are delegated to the existing engine boundary,
    /// avoiding a copied keyword table or unstable const string matching.
    Physics {
        engine: Option<&'static str>,
        operation: &'static str,
        required: &'static [&'static str],
    },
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
    "continued_fraction",
    "diophantine",
    "discrete_log",
    "divisor_count",
    "divisors",
    "factorint",
    "is_prime",
    "integer_nth_root",
    "mobius",
    "mod_inverse",
    "next_prime",
    "prev_prime",
    "prime",
    "prime_count",
    "prime_nth",
    "primepi",
    "primitive_root",
    "quadratic_residues",
    "totient",
];

#[cfg(test)]
const INTERPOLATION_EQUATION_NAMES: &[&str] = &[
    "bspline",
    "cubic_spline",
    "interpolate",
    "linear_interpolate",
    "nearest_interpolate",
    "polynomial_interpolate",
    "rbf_interpolate",
    "resample",
    "spline",
];

#[cfg(test)]
const STATISTICS_EQUATION_NAMES: &[&str] = &[
    "Corr",
    "Cov",
    "D_KL",
    "E",
    "H",
    "JS",
    "MI",
    "P",
    "Var",
    "bayes_update",
    "conditional_probability",
    "correlation",
    "covariance",
    "cross_entropy",
    "entropy",
    "expectation",
    "histogram",
    "js_divergence",
    "kl_divergence",
    "mean",
    "moment",
    "mutual_information",
    "probability",
    "quantile",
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
    /// `mean`-like: division leaves the integers, so an exact iterable reduces
    /// to a `rational` (`mean([1, 3])` is `2/1`) while any `float` keeps
    /// `float`; a tensor still reduces elementwise.
    RationalOrTensor,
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
    /// Approximate finite real vector with residual/method/iteration evidence.
    ApproxVector,
    /// Bounded LP verdict with optional incumbent fields and solver evidence.
    LinearProgram,
    /// Bounded QP/NLP/MIP verdict with explicit scope and optional evidence.
    OptimizationProgram,
    /// Exact simplicial invariants `(betti_numbers, simplex_counts, euler_characteristic)`.
    TopologySummary,
    /// Nested exact integer rows such as combinations, partitions, or components.
    NestedIntList,
    /// Weighted shortest-path result `(distance, vertices)`.
    GraphPath,
    /// Two-element tuple `(quotient, remainder)` following operand exactness.
    NumberPair,
    /// Two exact integers, such as `(solution, combined_modulus)`.
    ExactIntPair,
    /// Closed lower and upper quantity bounds, preserving the center dimension.
    QuantityPair,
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
            ReturnKind::RationalOrTensor => "rational | float | Tensor",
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
            ReturnKind::ApproxVector => "Approx[Vec]",
            ReturnKind::LinearProgram => "LinearProgramResult",
            ReturnKind::OptimizationProgram => "OptimizationResult",
            ReturnKind::TopologySummary => "tuple[list[int], list[int], int]",
            ReturnKind::NestedIntList => "list[list[int]]",
            ReturnKind::GraphPath => "tuple[float, list[int]]",
            ReturnKind::NumberPair => "tuple[int | rational | float, int | rational | float]",
            ReturnKind::ExactIntPair => "tuple[int, int]",
            ReturnKind::QuantityPair => "tuple[quantity, quantity]",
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
    /// Bounded coordinate, field, hull, simplex, or manifold operation.
    Geometry,
    /// Exact bounded finite simplicial-complex operation.
    Topology,
    /// Exact combinatorics, finite graph algorithms, or bounded discrete evolution.
    Discrete,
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
            ShapeBehavior::Geometry => "bounded geometry / manifold",
            ShapeBehavior::Topology => "finite simplicial topology",
            ShapeBehavior::Discrete => "bounded discrete / graph",
        }
    }
}

/// One native signature row. `example` is the canonical dispatch-proving call:
/// the consistency test executes it in a scratch session, so it must evaluate
/// successfully with `import math` and the row's `effects` granted.
#[derive(Clone, Copy, Debug)]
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

/// A function value actually invoked by a native operation, rather than stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallbackParameter {
    Positional(usize),
    Keyword(&'static str),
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
                if let KeywordPolicy::Bound { required, .. }
                | KeywordPolicy::Physics { required, .. } = self.keywords
                {
                    let mut keyword_only = required
                        .iter()
                        .filter(|name| !self.params.iter().any(|(param, _)| param == *name))
                        .peekable();
                    if keyword_only.peek().is_some() {
                        rendered.push("*".to_string());
                        rendered.extend(keyword_only.map(|name| (*name).to_string()));
                    }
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
            KeywordPolicy::Only(allowed) | KeywordPolicy::Bound { allowed, .. } => {
                allowed.contains(&name)
            }
            KeywordPolicy::Any => true,
            KeywordPolicy::Physics { .. } => self
                .keyword_names()
                .is_some_and(|allowed| allowed.contains(&name)),
        }
    }

    pub fn keyword_names(&self) -> Option<&'static [&'static str]> {
        match self.keywords {
            KeywordPolicy::Rejected => Some(&[]),
            KeywordPolicy::Only(allowed) | KeywordPolicy::Bound { allowed, .. } => Some(allowed),
            KeywordPolicy::Physics {
                engine, operation, ..
            } => Some(match engine {
                Some(engine) => crate::physics::method_keywords(engine, operation),
                None => crate::physics::module_keywords(operation),
            }),
            KeywordPolicy::Any => None,
        }
    }

    pub fn keyword_slot(&self, keyword: &str) -> Option<usize> {
        match self.keywords {
            KeywordPolicy::Only(_) | KeywordPolicy::Physics { .. } => {
                self.params.iter().position(|(name, _)| *name == keyword)
            }
            KeywordPolicy::Bound { slots, .. } => slots
                .iter()
                .find(|(name, _)| *name == keyword)
                .map(|(_, slot)| *slot)
                .or_else(|| self.params.iter().position(|(name, _)| *name == keyword)),
            KeywordPolicy::Rejected | KeywordPolicy::Any => None,
        }
    }

    /// Validate the call shape before any native implementation or effect gate.
    /// Names in `Only` which also name positional parameters bind those slots;
    /// other accepted names are genuine keyword-only options.
    pub fn validate_arguments<'a>(
        &self,
        positional: usize,
        keywords: impl Iterator<Item = &'a str> + Clone,
    ) -> Result<(), String> {
        for (ordinal, keyword) in keywords.clone().enumerate() {
            if keywords
                .clone()
                .take(ordinal)
                .any(|earlier| earlier == keyword)
            {
                return Err(format!(
                    "{} received duplicate keyword `{keyword}`",
                    self.qualified_name()
                ));
            }
            if !self.accepts_keyword(keyword) {
                return Err(format!(
                    "{} does not accept keyword `{keyword}`",
                    self.qualified_name()
                ));
            }
            if let Some(index) = self.keyword_slot(keyword) {
                if index < positional {
                    return Err(format!(
                        "{} received `{keyword}` both positionally and by keyword",
                        self.qualified_name()
                    ));
                }
                if keywords
                    .clone()
                    .take(ordinal)
                    .any(|earlier| self.keyword_slot(earlier) == Some(index))
                {
                    return Err(format!(
                        "{} received multiple keywords for the `{keyword}` slot",
                        self.qualified_name()
                    ));
                }
            }
        }
        if self.arity.max.is_some_and(|max| positional > max) {
            return Err(format!(
                "{} expects {}, got {positional} positional arguments",
                self.qualified_name(),
                self.arity_phrase()
            ));
        }
        for index in positional..self.arity.min {
            let bound = keywords
                .clone()
                .any(|keyword| self.keyword_slot(keyword) == Some(index));
            if !bound {
                return Err(format!(
                    "{} expects {}, got {positional} positional arguments",
                    self.qualified_name(),
                    self.arity_phrase()
                ));
            }
        }
        if let KeywordPolicy::Bound { required, .. } | KeywordPolicy::Physics { required, .. } =
            self.keywords
        {
            for name in required {
                if !keywords.clone().any(|keyword| keyword == *name)
                    && !self
                        .keyword_slot(name)
                        .is_some_and(|slot| slot < positional)
                {
                    return Err(format!(
                        "{} requires keyword `{name}`",
                        self.qualified_name()
                    ));
                }
            }
        }
        Ok(())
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

    /// Rational constructors accept one numeric value, or two exact integers;
    /// the numerator domain therefore depends on the admitted call arity.
    pub fn call_param_domain(&self, index: usize, positional: usize) -> ArgDomain {
        if self.family == "rational" && positional == 2 && index == 0 {
            ArgDomain::Int
        } else {
            self.param_domain(index)
        }
    }

    /// Callback authority follows the same schema as argument admission. The
    /// callable slots in sequence/stream/Tensor operations execute their input;
    /// sorted's optional key is keyword-only.
    pub fn callback_parameter(&self) -> Option<CallbackParameter> {
        if self.module == NativeModule::Builtin && self.name == "sorted" {
            return Some(CallbackParameter::Keyword("key"));
        }
        if matches!(
            self.module,
            NativeModule::Builtin
                | NativeModule::Receiver("Tensor.")
                | NativeModule::Namespace("stream.")
        ) {
            self.params
                .iter()
                .position(|(_, domain)| *domain == ArgDomain::Callable)
                .map(CallbackParameter::Positional)
        } else {
            None
        }
    }
}

const NUMBER_OR_TENSOR_X: &[(&str, ArgDomain)] = &[("x", ArgDomain::NumberOrTensor)];

const ANY_VALUE: &[(&str, ArgDomain)] = &[("value", ArgDomain::Any)];

const fn native_call(
    module: NativeModule,
    name: &'static str,
    min: usize,
    max: Option<usize>,
    params: &'static [(&'static str, ArgDomain)],
    keywords: KeywordPolicy,
    returns: ReturnKind,
    effects: &'static [&'static str],
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "native",
        arity: Arity { min, max },
        params,
        keywords,
        domain: doc,
        returns,
        shape: ShapeBehavior::ScalarOnly,
        effects,
        example,
        doc,
    }
}

const fn free(
    name: &'static str,
    min: usize,
    max: Option<usize>,
    params: &'static [(&'static str, ArgDomain)],
    keywords: KeywordPolicy,
    returns: ReturnKind,
    effects: &'static [&'static str],
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    native_call(
        NativeModule::Builtin,
        name,
        min,
        max,
        params,
        keywords,
        returns,
        effects,
        example,
        doc,
    )
}

/// The authoritative table. Ordering: math unary, `log`, math binary, checked
/// integer, integer rounding, math tensor forwards, math constants, rational
/// constructors, free tensor/embedding builtins, Lean adapter, equation operators.
pub const NATIVE_SIGNATURES: &[NativeSignature] = &[
    native_call(NativeModule::Namespace("physics."), "network", 0, Some(0), &[], KeywordPolicy::Physics { engine: None, operation: "network", required: &["rhs", "count", "state", "params", "dt"] }, ReturnKind::Domain("physics.network"), &[], "physics.network(rhs=physics_rhs, count=1, state=[1.0], params={}, dt=1ms)", "Native physics network; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "field", 0, Some(0), &[], KeywordPolicy::Physics { engine: None, operation: "field", required: &["shape", "spacing", "species", "dt"] }, ReturnKind::Domain("physics.field"), &[], "physics.field(shape=[2, 2, 2], spacing=1nm, species={\"A\": Quantity(1e-12, \"m^2/s\")}, dt=1ns)", "Native physics field; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "particles", 0, Some(0), &[], KeywordPolicy::Physics { engine: None, operation: "particles", required: &["box", "dynamics"] }, ReturnKind::Domain("physics.particles"), &[], "physics.particles(box=physics.periodic(10nm, 10nm, 10nm), dynamics=physics.brownian(310K, 1ns))", "Native physics particles; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "group", 1, Some(1), &[("members", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "group", required: &[] }, ReturnKind::Domain("physics.group"), &[], "physics.group({\"particles\": particles_value})", "Native physics group; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "periodic", 3, Some(3), &[("lx", ArgDomain::Any), ("ly", ArgDomain::Any), ("lz", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "periodic", required: &[] }, ReturnKind::Any, &[], "physics.periodic(10nm, 10nm, 10nm)", "Native physics periodic; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "sphere", 1, Some(1), &[("radius", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "sphere", required: &[] }, ReturnKind::Any, &[], "physics.sphere(10nm)", "Native physics sphere; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "slab", 3, Some(3), &[("lx", ArgDomain::Any), ("ly", ArgDomain::Any), ("lz", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "slab", required: &[] }, ReturnKind::Any, &[], "physics.slab(10nm, 10nm, 10nm)", "Native physics slab; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "brownian", 2, Some(2), &[("temperature", ArgDomain::Any), ("dt", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "brownian", required: &[] }, ReturnKind::Any, &[], "physics.brownian(310K, 1ns)", "Native physics brownian; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "langevin", 3, Some(3), &[("temperature", ArgDomain::Any), ("friction", ArgDomain::Any), ("dt", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "langevin", required: &[] }, ReturnKind::Any, &[], "physics.langevin(310K, 1e9s^-1, 1ps)", "Native physics langevin; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "verlet", 1, Some(1), &[("dt", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "verlet", required: &[] }, ReturnKind::Any, &[], "physics.verlet(1ps)", "Native physics verlet; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "doi_rate", 4, Some(4), &[("k_on", ArgDomain::Any), ("d_a", ArgDomain::Any), ("d_b", ArgDomain::Any), ("radius", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "doi_rate", required: &[] }, ReturnKind::Any, &[], "physics.doi_rate(Quantity(1e-22, \"m^3/s\"), Quantity(1e-12, \"m^2/s\"), Quantity(1e-12, \"m^2/s\"), 1nm)", "Native physics doi_rate; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "doi_k_on", 4, Some(4), &[("rate", ArgDomain::Any), ("d_a", ArgDomain::Any), ("d_b", ArgDomain::Any), ("radius", ArgDomain::Any)], KeywordPolicy::Physics { engine: None, operation: "doi_k_on", required: &[] }, ReturnKind::Any, &[], "physics.doi_k_on(Quantity(1e3, \"s^-1\"), Quantity(1e-12, \"m^2/s\"), Quantity(1e-12, \"m^2/s\"), 1nm)", "Native physics doi_k_on; accepted options are shared with the engine boundary."),
    native_call(NativeModule::Namespace("physics."), "decode", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "physics.decode(frame_value)", "Native physics frame decode operation."),
    native_call(NativeModule::Namespace("physics."), "bundle", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "physics.bundle([frame_value])", "Native physics frame bundle operation."),
    native_call(NativeModule::Receiver("physics.network."), "step", 0, Some(1), &[("n", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "step", required: &[] }, ReturnKind::Any, &[], "network_value.step(n=1)", "Native network step; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "advance", 1, Some(1), &[("duration", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "advance", required: &[] }, ReturnKind::Any, &[], "network_value.advance(1ns)", "Native network advance; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "run", 1, Some(1), &[("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "run", required: &[] }, ReturnKind::Any, &[], "network_value.run(1.0)", "Native network run; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "pause", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("network"), operation: "pause", required: &[] }, ReturnKind::Any, &[], "network_value.pause()", "Native network pause; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "stop", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("network"), operation: "stop", required: &[] }, ReturnKind::Any, &[], "network_value.stop()", "Native network stop; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "status", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("network"), operation: "status", required: &[] }, ReturnKind::Any, &[], "network_value.status()", "Native network status; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "observe", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("network"), operation: "observe", required: &[] }, ReturnKind::Any, &[], "network_value.observe()", "Native network observe; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "snapshot", 0, Some(1), &[("channels", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "snapshot", required: &[] }, ReturnKind::Any, &[], "network_value.snapshot(stream_id=1, entity_id=2, generation=0)", "Native network snapshot; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "journal", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("network"), operation: "journal", required: &[] }, ReturnKind::Any, &[], "network_value.journal()", "Native network journal; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "step", 0, Some(1), &[("n", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "step", required: &[] }, ReturnKind::Any, &[], "field_value.step(n=1)", "Native field step; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "advance", 1, Some(1), &[("duration", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "advance", required: &[] }, ReturnKind::Any, &[], "field_value.advance(1ns)", "Native field advance; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "run", 1, Some(1), &[("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "run", required: &[] }, ReturnKind::Any, &[], "field_value.run(1.0)", "Native field run; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "pause", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("field"), operation: "pause", required: &[] }, ReturnKind::Any, &[], "field_value.pause()", "Native field pause; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "stop", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("field"), operation: "stop", required: &[] }, ReturnKind::Any, &[], "field_value.stop()", "Native field stop; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "status", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("field"), operation: "status", required: &[] }, ReturnKind::Any, &[], "field_value.status()", "Native field status; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "observe", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("field"), operation: "observe", required: &[] }, ReturnKind::Any, &[], "field_value.observe()", "Native field observe; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "snapshot", 0, Some(1), &[("channels", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "snapshot", required: &[] }, ReturnKind::Any, &[], "field_value.snapshot(stream_id=1, entity_id=2, generation=0)", "Native field snapshot; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "journal", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("field"), operation: "journal", required: &[] }, ReturnKind::Any, &[], "field_value.journal()", "Native field journal; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "step", 0, Some(1), &[("n", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "step", required: &[] }, ReturnKind::Any, &[], "particles_value.step(n=1)", "Native particles step; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "advance", 1, Some(1), &[("duration", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "advance", required: &[] }, ReturnKind::Any, &[], "particles_value.advance(1ns)", "Native particles advance; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "run", 1, Some(1), &[("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "run", required: &[] }, ReturnKind::Any, &[], "particles_value.run(1.0)", "Native particles run; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "pause", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("particles"), operation: "pause", required: &[] }, ReturnKind::Any, &[], "particles_value.pause()", "Native particles pause; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "stop", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("particles"), operation: "stop", required: &[] }, ReturnKind::Any, &[], "particles_value.stop()", "Native particles stop; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "status", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("particles"), operation: "status", required: &[] }, ReturnKind::Any, &[], "particles_value.status()", "Native particles status; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "observe", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("particles"), operation: "observe", required: &[] }, ReturnKind::Any, &[], "particles_value.observe()", "Native particles observe; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "snapshot", 0, Some(1), &[("channels", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "snapshot", required: &[] }, ReturnKind::Any, &[], "particles_value.snapshot(stream_id=1, entity_id=2, generation=0)", "Native particles snapshot; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "journal", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("particles"), operation: "journal", required: &[] }, ReturnKind::Any, &[], "particles_value.journal()", "Native particles journal; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "step", 0, Some(1), &[("n", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("group"), operation: "step", required: &[] }, ReturnKind::Any, &[], "group_value.step(n=1)", "Native group step; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "advance", 1, Some(1), &[("duration", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("group"), operation: "advance", required: &[] }, ReturnKind::Any, &[], "group_value.advance(1ns)", "Native group advance; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "run", 1, Some(1), &[("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("group"), operation: "run", required: &[] }, ReturnKind::Any, &[], "group_value.run(1.0)", "Native group run; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "pause", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("group"), operation: "pause", required: &[] }, ReturnKind::Any, &[], "group_value.pause()", "Native group pause; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "stop", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("group"), operation: "stop", required: &[] }, ReturnKind::Any, &[], "group_value.stop()", "Native group stop; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "status", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("group"), operation: "status", required: &[] }, ReturnKind::Any, &[], "group_value.status()", "Native group status; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "observe", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("group"), operation: "observe", required: &[] }, ReturnKind::Any, &[], "group_value.observe()", "Native group observe; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.group."), "members", 0, Some(0), &[], KeywordPolicy::Physics { engine: Some("group"), operation: "members", required: &[] }, ReturnKind::Any, &[], "group_value.members()", "Native group members; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "couple", 4, Some(4), &[("state", ArgDomain::Any), ("edges", ArgDomain::Any), ("conductance", ArgDomain::Any), ("capacitance", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "couple", required: &[] }, ReturnKind::Any, &[], "network_value.couple(\"v\", [[0, 1]], 1pS, 1pF)", "Native network couple; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "set_coupling", 2, Some(2), &[("id", ArgDomain::Any), ("scale", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "set_coupling", required: &[] }, ReturnKind::Any, &[], "network_value.set_coupling(0, 0.5)", "Native network set_coupling; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "set_input", 2, Some(2), &[("name", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "set_input", required: &[] }, ReturnKind::Any, &[], "network_value.set_input(\"drive\", 0.5)", "Native network set_input; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "set_state", 2, Some(2), &[("name", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "set_state", required: &[] }, ReturnKind::Any, &[], "network_value.set_state(\"v\", 0.5)", "Native network set_state; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.network."), "read", 1, Some(1), &[("channel", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("network"), operation: "read", required: &[] }, ReturnKind::Any, &[], "network_value.read(\"v\")", "Native network read; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "dirichlet", 2, Some(2), &[("species", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "dirichlet", required: &[] }, ReturnKind::Any, &[], "field_value.dirichlet(\"A\", 1mM, voxels=[[0, 0, 0]])", "Native field dirichlet; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "set_dirichlet", 2, Some(2), &[("id", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "set_dirichlet", required: &[] }, ReturnKind::Any, &[], "field_value.set_dirichlet(0, 2mM)", "Native field set_dirichlet; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "source", 2, Some(2), &[("species", ArgDomain::Any), ("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "source", required: &[] }, ReturnKind::Any, &[], "field_value.source(\"A\", Quantity(0.0, \"mol/s\"), voxels=[[0, 0, 0]])", "Native field source; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "set_source", 2, Some(2), &[("id", ArgDomain::Any), ("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "set_source", required: &[] }, ReturnKind::Any, &[], "field_value.set_source(0, Quantity(0.0, \"mol/s\"))", "Native field set_source; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "add_source_amount", 2, Some(2), &[("id", ArgDomain::Any), ("amount", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "add_source_amount", required: &[] }, ReturnKind::Any, &[], "field_value.add_source_amount(0, 1amol)", "Native field add_source_amount; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "sample", 2, Some(2), &[("species", ArgDomain::Any), ("points", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "sample", required: &[] }, ReturnKind::Any, &[], "field_value.sample(\"A\", [[0nm, 0nm, 0nm]])", "Native field sample; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.field."), "slice", 3, Some(3), &[("species", ArgDomain::Any), ("axis", ArgDomain::Any), ("index", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("field"), operation: "slice", required: &[] }, ReturnKind::Any, &[], "field_value.slice(\"A\", 0, 0)", "Native field slice; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "species", 2, Some(2), &[("name", ArgDomain::Any), ("radius", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "species", required: &[] }, ReturnKind::Any, &[], "particles_value.species(\"D\", 1nm, diffusion=Quantity(1e-12, \"m^2/s\"))", "Native particles species; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "exclude_sphere", 3, Some(3), &[("species", ArgDomain::Any), ("center", ArgDomain::Any), ("radius", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "exclude_sphere", required: &[] }, ReturnKind::Any, &[], "particles_value.exclude_sphere(\"A\", [0nm, 0nm, 0nm], 1nm)", "Native particles exclude_sphere; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "pair", 2, Some(2), &[("a", ArgDomain::Any), ("b", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "pair", required: &["energy", "cutoff"] }, ReturnKind::Any, &[], "particles_value.pair(\"A\", \"B\", energy=pair_energy, cutoff=\"contact\")", "Native particles pair; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "external", 1, Some(1), &[("species", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "external", required: &["energy"] }, ReturnKind::Any, &[], "particles_value.external(\"A\", energy=external_energy)", "Native particles external; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "drift", 1, Some(1), &[("species", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "drift", required: &["velocity"] }, ReturnKind::Any, &[], "particles_value.drift(\"A\", velocity=drift_velocity)", "Native particles drift; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "tracks", 1, Some(1), &[("polylines", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "tracks", required: &["speed", "on_rate", "off_rate", "capture", "species"] }, ReturnKind::Any, &[], "particles_value.tracks([[[0nm, 0nm, 0nm], [2nm, 0nm, 0nm]]], speed=Quantity(1.0, \"nm/s\"), on_rate=1s^-1, off_rate=1s^-1, capture=1nm, species=\"A\")", "Native particles tracks; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "fuse", 5, Some(5), &[("a", ArgDomain::Any), ("b", ArgDomain::Any), ("product", ArgDomain::Any), ("rate", ArgDomain::Any), ("radius", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "fuse", required: &[] }, ReturnKind::Any, &[], "particles_value.fuse(\"A\", \"B\", \"C\", 1s^-1, 2nm)", "Native particles fuse; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "split", 4, Some(4), &[("c", ArgDomain::Any), ("products", ArgDomain::Any), ("rate", ArgDomain::Any), ("separation", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "split", required: &[] }, ReturnKind::Any, &[], "particles_value.split(\"C\", [\"A\", \"B\"], 1s^-1, 3nm)", "Native particles split; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "convert", 3, Some(3), &[("a", ArgDomain::Any), ("b", ArgDomain::Any), ("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "convert", required: &[] }, ReturnKind::Any, &[], "particles_value.convert(\"A\", \"B\", 1s^-1)", "Native particles convert; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "reaction_placement", 1, Some(1), &[("policy", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "reaction_placement", required: &[] }, ReturnKind::Any, &[], "particles_value.reaction_placement(\"nonoverlap\")", "Native particles reaction_placement; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "states", 3, Some(3), &[("species", ArgDomain::Any), ("names", ArgDomain::Any), ("transitions", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "states", required: &[] }, ReturnKind::Any, &[], "particles_value.states(\"B\", [\"ready\", \"active\"], [(\"ready\", \"active\", 1s^-1)])", "Native particles states; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "supply", 3, Some(3), &[("species", ArgDomain::Any), ("state", ArgDomain::Any), ("rate", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "supply", required: &[] }, ReturnKind::Any, &[], "particles_value.supply(\"A\", \"active\", 1s^-1)", "Native particles supply; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "sites", 2, Some(2), &[("name", ArgDomain::Any), ("points", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "sites", required: &[] }, ReturnKind::Any, &[], "particles_value.sites(\"site\", [[0nm, 0nm, 0nm]])", "Native particles sites; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "conserve", 2, Some(2), &[("name", ArgDomain::Any), ("weights", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "conserve", required: &[] }, ReturnKind::Any, &[], "particles_value.conserve(\"inventory\", {\"A\": 1.0, \"B\": 1.0, \"C\": 2.0})", "Native particles conserve; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "place", 1, Some(2), &[("species", ArgDomain::Any), ("count", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "place", required: &[] }, ReturnKind::Any, &[], "particles_value.place(\"A\", 1)", "Native particles place; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "add", 2, Some(2), &[("species", ArgDomain::Any), ("positions", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "add", required: &[] }, ReturnKind::Any, &[], "particles_value.add(\"A\", [[4nm, 0nm, 0nm]])", "Native particles add; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "remove", 1, Some(1), &[("ids", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "remove", required: &[] }, ReturnKind::Any, &[], "particles_value.remove([])", "Native particles remove; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "set_input", 2, Some(2), &[("name", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "set_input", required: &[] }, ReturnKind::Any, &[], "particles_value.set_input(\"drive\", 0.5)", "Native particles set_input; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("physics.particles."), "read", 1, Some(1), &[("channel", ArgDomain::Any)], KeywordPolicy::Physics { engine: Some("particles"), operation: "read", required: &[] }, ReturnKind::Any, &[], "particles_value.read(\"position\")", "Native particles read; positional slots and engine options share one validated contract."),
    native_call(NativeModule::Receiver("str."), "replace", 2, Some(2), &[("from", ArgDomain::Any), ("to", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "\"aba\".replace(\"a\", \"x\")", "Native str.replace method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "split", 0, Some(1), &[("separator", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "\"a b\".split()", "Native str.split method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "strip", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.strip()", "Native str.strip method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "lstrip", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.lstrip()", "Native str.lstrip method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "rstrip", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.rstrip()", "Native str.rstrip method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "lower", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.lower()", "Native str.lower method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "upper", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.upper()", "Native str.upper method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "capitalize", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.capitalize()", "Native str.capitalize method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "title", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "str_value.title()", "Native str.title method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "isdigit", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.isdigit()", "Native str.isdigit method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "isalpha", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.isalpha()", "Native str.isalpha method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "isalnum", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.isalnum()", "Native str.isalnum method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "isspace", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.isspace()", "Native str.isspace method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "find", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "str_value.find(\"x\")", "Native str.find method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "rfind", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "str_value.rfind(\"x\")", "Native str.rfind method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "count", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "str_value.count(\"x\")", "Native str.count method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "startswith", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.startswith(\"x\")", "Native str.startswith method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "endswith", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.endswith(\"x\")", "Native str.endswith method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "contains", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "str_value.contains(\"x\")", "Native str.contains method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "substring", 0, Some(2), &[("start", ArgDomain::Any), ("length", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "\"abc\".substring(1, 2)", "Native str.substring method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "slice", 0, Some(2), &[("start", ArgDomain::Any), ("stop", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "\"abc\".slice(1, 2)", "Native str.slice method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "repeat", 1, Some(1), &[("count", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "\"x\".repeat(2)", "Native str.repeat method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "len", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "\"abc\".len()", "Native str.len method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "join", 1, Some(1), &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "\",\".join([\"a\", \"b\"])", "Native str.join method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("str."), "encode", 0, Some(1), &[("encoding", ArgDomain::Any)], KeywordPolicy::Only(&["encoding"]), ReturnKind::Any, &[], "\"hello\".encode(encoding=\"utf-8\")", "Encode UTF-8 with one optional positional or keyword encoding name."),
    native_call(NativeModule::Receiver("bytes."), "decode", 0, Some(1), &[("encoding", ArgDomain::Any)], KeywordPolicy::Only(&["encoding"]), ReturnKind::Text, &[], "bytes([65]).decode(encoding=\"utf-8\")", "Decode UTF-8 with one optional positional or keyword encoding name."),
    native_call(NativeModule::Receiver("list."), "append", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.append(\"x\")", "Native list.append method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "extend", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.extend([\"y\"])", "Native list.extend method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "contains", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.contains(\"x\")", "Native list.contains method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "index", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.index(\"x\")", "Native list.index method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "count", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.count(\"x\")", "Native list.count method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "join", 0, Some(1), &[("separator", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "[\"a\", \"b\"].join(\",\")", "Native list.join method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "pop", 0, Some(1), &[("index", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.pop()", "Native list.pop method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "insert", 2, Some(2), &[("index", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.insert(0, \"y\")", "Native list.insert method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "reverse", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.reverse()", "Native list.reverse method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "sort", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.sort()", "Native list.sort method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "first", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.first()", "Native list.first method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "last", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.last()", "Native list.last method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("list."), "slice", 0, Some(2), &[("start", ArgDomain::Any), ("stop", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "list_value.slice()", "Native list.slice method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "keys", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.keys()", "Native dict.keys method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "values", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.values()", "Native dict.values method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "items", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.items()", "Native dict.items method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "len", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.len()", "Native dict.len method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "size", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.size()", "Native dict.size method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "contains", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.contains(\"x\")", "Native dict.contains method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "has", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.has(\"x\")", "Native dict.has method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "update", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.update({\"y\": 2})", "Native dict.update method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "set", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.set(\"x\", \"x\")", "Native dict.set method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "put", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.put(\"x\", \"x\")", "Native dict.put method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "get", 1, Some(2), &[("key", ArgDomain::Any), ("default", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.get(\"x\")", "Native dict.get method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "pop", 1, Some(2), &[("key", ArgDomain::Any), ("default", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.pop(\"x\")", "Native dict.pop method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "remove", 1, Some(2), &[("key", ArgDomain::Any), ("default", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.remove(\"x\")", "Native dict.remove method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("dict."), "setdefault", 1, Some(2), &[("key", ArgDomain::Any), ("default", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict_value.setdefault(\"x\")", "Native dict.setdefault method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Task."), "cancel", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "task_value.cancel()", "Native Task.cancel method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Task."), "join", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "task_value.join()", "Native Task.join method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Task."), "status", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "task_value.status()", "Native Task.status method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Code."), "digest", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "code_value.digest()", "Native Code.digest method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Code."), "sandbox", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "code_value.sandbox()", "Native Code.sandbox method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Code."), "trust", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "code_value.trust()", "Native Code.trust method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Code."), "run", 0, None, &[("arguments", ArgDomain::Any)], KeywordPolicy::Any, ReturnKind::Any, &["code.exec"], "code_value.run()", "Forward unique arguments to the admitted callable; its own parameter schema is enforced before execution."),
    native_call(NativeModule::Receiver("Model."), "with", 1, Some(1), &[("config", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "model_value.with({\"temperature\": 0.2})", "Native Model.with method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("StructType."), "parse", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "structtype_value.parse({\"value\": 1})", "Native StructType.parse method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Signal."), "wait", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "signal_value.wait()", "Native Signal.wait method; arguments exclude the receiver."),
    native_call(NativeModule::Receiver("Quantity."), "to", 1, Some(1), &[("unit", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Domain("quantity"), &[], "2s.to(\"ms\")", "Return a quantity with a dimension-compatible display unit."),
    native_call(NativeModule::Receiver("Quantity."), "value_in", 1, Some(1), &[("unit", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Float, &[], "2s.value_in(\"ms\")", "Return the magnitude in a dimension-compatible unit as a plain float."),
    native_call(NativeModule::Receiver("Quantity."), "to_celsius", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Float, &[], "310K.to_celsius()", "Return the affine Celsius reading as a plain float; the receiver must be temperature."),
    native_call(NativeModule::Namespace("log."), "*", 0, Some(1), &[("message", ArgDomain::Any)], KeywordPolicy::Any, ReturnKind::Any, &["observe.record"], "log.info(\"hello\", count=1)", "Write an optional message and unique structured keyword fields at the selected log level."),
    native_call(NativeModule::Namespace("path."), "join", 0, None, &[("parts", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.join(\"a\", \"b\")", "Native path.join operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "basename", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.basename(\"x\")", "Native path.basename operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "name", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.name(\"x\")", "Native path.name operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "file_name", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.file_name(\"x\")", "Native path.file_name operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "dirname", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.dirname(\"x\")", "Native path.dirname operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "parent", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.parent(\"x\")", "Native path.parent operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "extension", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.extension(\"x\")", "Native path.extension operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "ext", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.ext(\"x\")", "Native path.ext operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "stem", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.stem(\"x\")", "Native path.stem operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "file_stem", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.file_stem(\"x\")", "Native path.file_stem operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "is_absolute", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.is_absolute(\"x\")", "Native path.is_absolute operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "is_relative", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.is_relative(\"x\")", "Native path.is_relative operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "normalize", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.normalize(\"x\")", "Native path.normalize operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "components", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.components(\"x\")", "Native path.components operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "split", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.split(\"x\")", "Native path.split operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "contains_parent_ref", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.contains_parent_ref(\"x\")", "Native path.contains_parent_ref operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "exists", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "path.exists(\"sema.toml\")", "Native path.exists operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "with_extension", 2, Some(2), &[("path", ArgDomain::Any), ("other", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.with_extension(\"x\", \"x\")", "Native path.with_extension operation; positional arguments only."),
    native_call(NativeModule::Namespace("path."), "is_relative_to", 2, Some(2), &[("path", ArgDomain::Any), ("other", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "path.is_relative_to(\"x\", \"x\")", "Native path.is_relative_to operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "read", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.read(\"x\")", "Native fs.read operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "read_text", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.read_text(\"x\")", "Native fs.read_text operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "read_bytes", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.read_bytes(\"x\")", "Native fs.read_bytes operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "read_json", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.read_json(\"x\")", "Native fs.read_json operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "read_csv", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.read_csv(\"x\")", "Native fs.read_csv operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "exists", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.exists(\"x\")", "Native fs.exists operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "is_dir", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.is_dir(\"x\")", "Native fs.is_dir operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "is_file", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.is_file(\"x\")", "Native fs.is_file operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "list", 0, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "fs.list()", "Native fs.list operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "write", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.write(\"x\", \"x\")", "Native fs.write operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "write_text", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.write_text(\"x\", \"x\")", "Native fs.write_text operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "write_bytes", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.write_bytes(\"x\", bytes([65]))", "Native fs.write_bytes operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "append", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.append(\"x\", \"x\")", "Native fs.append operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "copy", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read", "fs.write"], "fs.copy(\"x\", \"copy-x\")", "Native fs.copy operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "move", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.move(\"x\", \"moved-x\")", "Native fs.move operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "rename", 2, Some(2), &[("path", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.rename(\"x\", \"moved-x\")", "Native fs.rename operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "remove", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.remove(\"x\")", "Native fs.remove operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "delete", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.delete(\"x\")", "Native fs.delete operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "mkdir", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.mkdir(\"created-dir\")", "Native fs.mkdir operation; positional arguments only."),
    native_call(NativeModule::Namespace("fs."), "touch", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "fs.touch(\"x\")", "Native fs.touch operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "var", 1, Some(1), &[("name", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["env.read"], "env.var(\"x\")", "Native env.var operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "get", 1, Some(1), &[("name", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["env.read"], "env.get(\"x\")", "Native env.get operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "read", 1, Some(1), &[("name", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["env.read"], "env.read(\"x\")", "Native env.read operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "has", 1, Some(1), &[("name", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["env.read"], "env.has(\"x\")", "Native env.has operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "all", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["env.read"], "env.all()", "Native env.all operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "set", 2, Some(2), &[("name", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["env.write"], "env.set(\"x\", \"x\")", "Native env.set operation; positional arguments only."),
    native_call(NativeModule::Namespace("env."), "unset", 1, Some(1), &[("name", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["env.write"], "env.unset(\"x\")", "Native env.unset operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "set", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.set(\"x\", \"x\")", "Native memory.set operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "put", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.put(\"x\", \"x\")", "Native memory.put operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "store", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.store(\"x\", \"x\")", "Native memory.store operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "retain", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.retain(\"x\", \"x\")", "Native memory.retain operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "get", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.get(\"x\")", "Native memory.get operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "recall", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.recall(\"x\")", "Native memory.recall operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "query", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.query(\"x\")", "Native memory.query operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "has", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.has(\"x\")", "Native memory.has operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "search", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.search(\"x\")", "Native memory.search operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "delete", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.delete(\"x\")", "Native memory.delete operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "remove", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.remove(\"x\")", "Native memory.remove operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "forget", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.forget(\"x\")", "Native memory.forget operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "keys", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.keys()", "Native memory.keys operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "list", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.read"], "memory.list()", "Native memory.list operation; positional arguments only."),
    native_call(NativeModule::Namespace("memory."), "clear", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["memory.write"], "memory.clear()", "Native memory.clear operation; positional arguments only."),
    native_call(NativeModule::Namespace("proc."), "run", 1, Some(2), &[("program", ArgDomain::Any), ("arguments", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["proc.run"], "proc.run(\"true\")", "Execute a program and optional positional argv; no timeout keyword is supported."),
    native_call(NativeModule::Namespace("proc."), "spawn", 1, Some(2), &[("program", ArgDomain::Any), ("arguments", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["proc.run"], "proc.spawn(\"true\")", "Execute a program and optional positional argv; no timeout keyword is supported."),
    native_call(NativeModule::Namespace("proc."), "exec", 1, Some(2), &[("program", ArgDomain::Any), ("arguments", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["proc.run"], "proc.exec(\"true\")", "Execute a program and optional positional argv; no timeout keyword is supported."),
    native_call(NativeModule::Namespace("proc."), "shell", 1, Some(1), &[("command", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["proc.run"], "proc.shell(\"true\")", "Native proc.shell operation; positional arguments only."),
    native_call(NativeModule::Namespace("net."), "connect", 1, Some(1), &[("target", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.connect(net_target)", "Native net.connect operation; positional arguments only."),
    native_call(NativeModule::Namespace("net."), "get", 1, Some(2), &[("url", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.get(net_url, {\"timeout_ms\": 1000})", "HTTP operation with an optional positional options dictionary (headers, query, authentication, timeout_ms); keywords are rejected."),
    native_call(NativeModule::Namespace("net."), "delete", 1, Some(2), &[("url", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.delete(net_url, {\"timeout_ms\": 1000})", "HTTP operation with an optional positional options dictionary (headers, query, authentication, timeout_ms); keywords are rejected."),
    native_call(NativeModule::Namespace("net."), "head", 1, Some(2), &[("url", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.head(net_url, {\"timeout_ms\": 1000})", "HTTP operation with an optional positional options dictionary (headers, query, authentication, timeout_ms); keywords are rejected."),
    native_call(NativeModule::Namespace("net."), "post", 1, Some(3), &[("url", ArgDomain::Any), ("body", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.post(net_url, \"{}\", {\"timeout_ms\": 1000})", "HTTP operation with optional positional body and options dictionary; keywords are rejected."),
    native_call(NativeModule::Namespace("net."), "put", 1, Some(3), &[("url", ArgDomain::Any), ("body", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.put(net_url, \"{}\", {\"timeout_ms\": 1000})", "HTTP operation with optional positional body and options dictionary; keywords are rejected."),
    native_call(NativeModule::Namespace("net."), "patch", 1, Some(3), &[("url", ArgDomain::Any), ("body", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.patch(net_url, \"{}\", {\"timeout_ms\": 1000})", "HTTP operation with optional positional body and options dictionary; keywords are rejected."),
    native_call(NativeModule::Namespace("net."), "fetch", 1, Some(2), &[("url", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.fetch(net_url, {\"timeout_ms\": 1000})", "Native net.fetch operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "exec", 1, Some(1), &[("command", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["code.exec"], "code.exec(\"true\")", "Native code.exec operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "patch", 3, Some(3), &[("path", ArgDomain::Any), ("find", ArgDomain::Any), ("replacement", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["code.patch"], "code.patch(\"x\", \"x\", \"x\")", "Native code.patch operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "gen", 1, Some(1), &[("prompt", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "code.gen(\"x\")", "Native code.gen operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "hotpatch", 1, Some(1), &[("source", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["code.patch"], "code.hotpatch(\"def patch_target() -> int !{}:\\n    return 2\\n\")", "Native code.hotpatch operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "reload", 1, Some(1), &[("source", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["code.patch"], "code.reload(\"def patch_target() -> int !{}:\\n    return 2\\n\")", "Native code.reload operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "revert", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["code.patch"], "code.revert()", "Native code.revert operation; positional arguments only."),
    native_call(NativeModule::Namespace("code."), "patches", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "code.patches()", "Native code.patches operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "query", 1, Some(2), &[("sql", ArgDomain::Any), ("parameters", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.read"], "db.query(\"SELECT 1\")", "Native db.query operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "read", 1, Some(2), &[("sql", ArgDomain::Any), ("parameters", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.read"], "db.read(\"SELECT 1\")", "Native db.read operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "select", 1, Some(2), &[("sql", ArgDomain::Any), ("parameters", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.read"], "db.select(\"SELECT 1\")", "Native db.select operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "exec", 1, Some(2), &[("sql", ArgDomain::Any), ("parameters", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.write"], "db.exec(\"CREATE TABLE IF NOT EXISTS native_probe(x INTEGER)\")", "Native db.exec operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "write", 1, Some(2), &[("sql", ArgDomain::Any), ("parameters", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.write"], "db.write(\"CREATE TABLE IF NOT EXISTS native_probe(x INTEGER)\")", "Native db.write operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "run", 1, Some(2), &[("sql", ArgDomain::Any), ("parameters", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.write"], "db.run(\"CREATE TABLE IF NOT EXISTS native_probe(x INTEGER)\")", "Native db.run operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "count", 1, Some(1), &[("table", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.read"], "db.count(\"x\")", "Native db.count operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "clear", 1, Some(1), &[("table", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.write"], "db.clear(\"x\")", "Native db.clear operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "drop", 1, Some(1), &[("table", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.write"], "db.drop(\"x\")", "Native db.drop operation; positional arguments only."),
    native_call(NativeModule::Namespace("db."), "insert", 2, Some(2), &[("table", ArgDomain::Any), ("row", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["db.write"], "db.insert(\"x\", {\"x\": \"value\"})", "Native db.insert operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "render", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "ui.render()", "Native ui.render operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "show", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "ui.show()", "Native ui.show operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "print", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "ui.print()", "Native ui.print operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "display", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "ui.display()", "Native ui.display operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "update", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "ui.update()", "Native ui.update operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "notify", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.notify"], "ui.notify()", "Native ui.notify operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "alert", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.notify"], "ui.alert()", "Native ui.alert operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "prompt", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["human.approve"], "ui.prompt()", "Native ui.prompt operation; positional arguments only."),
    native_call(NativeModule::Namespace("ui."), "input", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["human.approve"], "ui.input()", "Native ui.input operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "read_file", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "io.read_file(\"x\")", "Native io.read_file operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "read", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "io.read(\"x\")", "Native io.read operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "lines", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "io.lines(\"x\")", "Native io.lines operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "exists", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "io.exists(\"x\")", "Native io.exists operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "write_file", 2, Some(2), &[("path", ArgDomain::Any), ("content", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "io.write_file(\"x\", \"x\")", "Native io.write_file operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "write", 2, Some(2), &[("path", ArgDomain::Any), ("content", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.write"], "io.write(\"x\", \"x\")", "Native io.write operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "print", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "io.print()", "Native io.print operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "println", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "io.println()", "Native io.println operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "print_line", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.render"], "io.print_line()", "Native io.print_line operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "eprint", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.notify"], "io.eprint()", "Native io.eprint operation; positional arguments only."),
    native_call(NativeModule::Namespace("io."), "error", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ui.notify"], "io.error()", "Native io.error operation; positional arguments only."),
    native_call(NativeModule::Namespace("http."), "serve", 2, Some(3), &[("port", ArgDomain::Any), ("handler", ArgDomain::Any), ("host", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.listen"], "http.serve(0, req => {\"status\": 200, \"body\": \"ok\"}, \"127.0.0.1\")", "Serve a callback on a positional port with an optional positional bind host."),
    native_call(NativeModule::Namespace("clock."), "now", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "clock.now()", "Native clock.now operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "now_epoch_s", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "clock.now_epoch_s()", "Native clock.now_epoch_s operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "epoch_s", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "clock.epoch_s()", "Native clock.epoch_s operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "epoch", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "clock.epoch()", "Native clock.epoch operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "now_ms", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "clock.now_ms()", "Native clock.now_ms operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "epoch_ms", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &[], "clock.epoch_ms()", "Native clock.epoch_ms operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "wall_s", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["clock.read"], "clock.wall_s()", "Native clock.wall_s operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "wall_now", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["clock.read"], "clock.wall_now()", "Native clock.wall_now operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "wall_ms", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["clock.read"], "clock.wall_ms()", "Native clock.wall_ms operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "mono_ms", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["clock.read"], "clock.mono_ms()", "Native clock.mono_ms operation; positional arguments only."),
    native_call(NativeModule::Namespace("clock."), "sleep", 1, Some(1), &[("duration", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["clock.sleep"], "clock.sleep(0s)", "Native clock.sleep operation; positional arguments only."),
    native_call(NativeModule::Namespace("csv."), "read_rows", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "csv.read_rows(\"x\")", "Native csv.read_rows operation; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "parse", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "json.parse(\"x\")", "Read a confined project file and decode public JSON; requires fs.read. The argument is a path, not JSON text; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "read", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "json.read(\"x\")", "Read a confined project file and decode public JSON; requires fs.read. The argument is a path, not JSON text; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "items", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "json.items(\"x\")", "Read a confined project file and decode public JSON; requires fs.read. The argument is a path, not JSON text; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "stringify", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "json.stringify({})", "Native json.stringify operation; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "dumps", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "json.dumps({})", "Native json.dumps operation; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "encode", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &[], "json.encode({})", "Native json.encode operation; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "decode", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "json.decode(\"{}\")", "Decode public JSON text without filesystem access; positional arguments only."),
    native_call(NativeModule::Namespace("json."), "loads", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "json.loads(\"{}\")", "Decode public JSON text without filesystem access; positional arguments only."),
    native_call(NativeModule::Namespace("toml."), "parse", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "toml.parse(\"x\")", "Native toml.parse operation; positional arguments only."),
    native_call(NativeModule::Namespace("toml."), "read", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "toml.read(\"x\")", "Native toml.read operation; positional arguments only."),
    native_call(NativeModule::Namespace("toml."), "decode", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "toml.decode(\"x = 1\")", "Native toml.decode operation; positional arguments only."),
    native_call(NativeModule::Namespace("toml."), "loads", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "toml.loads(\"x = 1\")", "Native toml.loads operation; positional arguments only."),
    native_call(NativeModule::Namespace("yaml."), "parse", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "yaml.parse(\"x\")", "Native yaml.parse operation; positional arguments only."),
    native_call(NativeModule::Namespace("yaml."), "read", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "yaml.read(\"x\")", "Native yaml.read operation; positional arguments only."),
    native_call(NativeModule::Namespace("yaml."), "decode", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "yaml.decode(\"x: 1\" )", "Native yaml.decode operation; positional arguments only."),
    native_call(NativeModule::Namespace("yaml."), "loads", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "yaml.loads(\"x: 1\")", "Native yaml.loads operation; positional arguments only."),
    native_call(NativeModule::Namespace("crypto."), "sha256", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "crypto.sha256(\"hello\")", "Native crypto.sha256 operation; positional arguments only."),
    native_call(NativeModule::Namespace("crypto."), "sha256_json", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "crypto.sha256_json({})", "Native crypto.sha256_json operation; positional arguments only."),
    native_call(NativeModule::Namespace("crypto."), "file_sha256", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "crypto.file_sha256(\"x\")", "Native crypto.file_sha256 operation; positional arguments only."),
    native_call(NativeModule::Namespace("binary."), "decode_bytes", 3, Some(3), &[("payload", ArgDomain::Any), ("expected_sha256", ArgDomain::Any), ("max_items", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "binary.decode_bytes(\"\", \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\", 0)", "Native binary.decode_bytes operation; positional arguments only."),
    native_call(NativeModule::Namespace("binary."), "decode_u16_le", 3, Some(3), &[("payload", ArgDomain::Any), ("expected_sha256", ArgDomain::Any), ("max_items", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "binary.decode_u16_le(\"\", \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\", 0)", "Native binary.decode_u16_le operation; positional arguments only."),
    native_call(NativeModule::Namespace("binary."), "decode_f32_le", 3, Some(3), &[("payload", ArgDomain::Any), ("expected_sha256", ArgDomain::Any), ("max_items", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "binary.decode_f32_le(\"\", \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\", 0)", "Native binary.decode_f32_le operation; positional arguments only."),
    native_call(NativeModule::Namespace("sql."), "read_only", 1, Some(1), &[("sql", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "sql.read_only(\"SELECT 1\")", "Native sql.read_only operation; positional arguments only."),
    native_call(NativeModule::Namespace("sql."), "has_parameter", 2, Some(2), &[("sql", ArgDomain::Any), ("parameter", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "sql.has_parameter(\"SELECT {x}\", \"x\")", "Native sql.has_parameter operation; positional arguments only."),
    native_call(NativeModule::Namespace("protocol."), "open", 1, Some(1), &[("protocol_or_session", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "protocol.open(\"RegistryProtocol\")", "Native protocol.open operation; positional arguments only."),
    native_call(NativeModule::Namespace("protocol."), "state", 1, Some(1), &[("protocol_or_session", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "protocol.state(protocol.open(\"RegistryProtocol\"))", "Native protocol.state operation; positional arguments only."),
    native_call(NativeModule::Namespace("protocol."), "step", 2, Some(2), &[("session", ArgDomain::Any), ("state", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "protocol.step(protocol.open(\"RegistryProtocol\"), \"done\")", "Native protocol.step operation; positional arguments only."),
    native_call(NativeModule::Namespace("protocol."), "can", 2, Some(2), &[("session", ArgDomain::Any), ("state", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "protocol.can(protocol.open(\"RegistryProtocol\"), \"done\")", "Native protocol.can operation; positional arguments only."),
    native_call(NativeModule::Namespace("skills."), "load", 1, Some(1), &[("path_or_skills", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "skills.load(\"skills/probe.md\")", "Native skills.load operation; positional arguments only."),
    native_call(NativeModule::Namespace("skills."), "dir", 1, Some(1), &[("path_or_skills", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "skills.dir(\"skills\")", "Native skills.dir operation; positional arguments only."),
    native_call(NativeModule::Namespace("skills."), "context", 1, Some(1), &[("path_or_skills", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "skills.context([{\"name\": \"probe\", \"instructions\": \"Keep exact evidence.\"}])", "Native skills.context operation; positional arguments only."),
    native_call(NativeModule::Namespace("skills."), "register", 2, Some(2), &[("model", ArgDomain::Any), ("skills", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "skills.register(model_value, [{\"name\": \"probe\", \"instructions\": \"Keep exact evidence.\"}])", "Native skills.register operation; positional arguments only."),
    native_call(NativeModule::Namespace("mcp."), "tools", 1, Some(1), &[("server_or_session", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ffi.call"], "mcp.tools(\"/bin/sh one-shot.sh\")", "Native mcp.tools operation; positional arguments only."),
    native_call(NativeModule::Namespace("mcp."), "connect", 1, Some(1), &[("server_or_session", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ffi.call"], "mcp.connect(\"/bin/sh one-shot.sh\")", "Native mcp.connect operation; positional arguments only."),
    native_call(NativeModule::Namespace("mcp."), "close", 1, Some(1), &[("server_or_session", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ffi.call"], "mcp.close(mcp_session)", "Native mcp.close operation; positional arguments only."),
    native_call(NativeModule::Namespace("mcp."), "as_skills", 1, Some(1), &[("server_or_session", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ffi.call"], "mcp.as_skills(\"/bin/sh one-shot.sh\")", "Native mcp.as_skills operation; positional arguments only."),
    native_call(NativeModule::Namespace("mcp."), "call", 2, Some(3), &[("server_or_session", ArgDomain::Any), ("tool", ArgDomain::Any), ("arguments", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ffi.call"], "mcp.call(\"/bin/sh one-shot.sh\", \"probe\", {})", "Native mcp.call operation; positional arguments only."),
    native_call(NativeModule::Namespace("tools."), "schema", 1, Some(1), &[("tools", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["ffi.call"], "tools.schema([])", "Native tools.schema operation; positional arguments only."),
    native_call(NativeModule::Namespace("tools."), "run", 2, Some(2), &[("request", ArgDomain::Any), ("tools", ArgDomain::Any)], KeywordPolicy::Only(&["max_steps"]), ReturnKind::Any, &["ffi.call"], "tools.run(\"hello\", [], max_steps=1)", "Run a bounded model/tool loop; max_steps is an applied keyword-only cap."),
    native_call(NativeModule::Namespace("stream."), "fold", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Only(&["window", "budget"]), ReturnKind::Any, &[], "stream.fold(\"hello\", window=20, budget=10)", "Fold text with applied window and token-budget options."),
    native_call(NativeModule::Namespace("stream."), "fold_file", 1, Some(1), &[("path", ArgDomain::Any)], KeywordPolicy::Only(&["window", "budget"]), ReturnKind::Any, &["fs.read"], "stream.fold_file(\"sema.toml\", window=20, budget=10)", "Fold a file with applied window and token-budget options."),
    native_call(NativeModule::Namespace("stream."), "map", 2, Some(2), &[("text", ArgDomain::Any), ("callback", ArgDomain::Callable)], KeywordPolicy::Only(&["window"]), ReturnKind::Any, &[], "stream.map(\"hello\", lambda x: x, window=20)", "Apply a callback to each window of text."),
    native_call(NativeModule::Namespace("stream."), "windows", 1, Some(1), &[("text", ArgDomain::Any)], KeywordPolicy::Only(&["window"]), ReturnKind::Any, &[], "stream.windows(\"hello\", window=20)", "Split text into applied-size windows."),
    native_call(NativeModule::Namespace("stream."), "search", 1, Some(2), &[("text", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["query", "window", "k", "top_k"], slots: &[("query", 1), ("k", 2), ("top_k", 2)], required: &[] }, ReturnKind::Any, &["model.embed"], "stream.search(\"hello\", query=\"hello\", k=1)", "Rank text windows with a query and one k/top_k result cap."),
    native_call(NativeModule::Namespace("semantic."), "filter", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.filter(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "rank", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.rank(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "map", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.map(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "extract", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.extract(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "summarize", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.summarize(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "unique", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "semantic.unique(\"x\")", "Exact first-occurrence uniqueness; no instruction or ignored option is accepted."),
    native_call(NativeModule::Namespace("semantic."), "correct", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "semantic.correct(\"x\")", "The reference executor returns the subject unchanged; no ignored correction instruction is accepted."),
    native_call(NativeModule::Namespace("semantic."), "query", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.query(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "select", 1, Some(2), &[("subject", ArgDomain::Any), ("query", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["by", "criteria", "instruction", "pattern", "question"], slots: &[("by", 1), ("criteria", 1), ("instruction", 1), ("pattern", 1), ("question", 1)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.select(\"x\")", "Apply one semantic instruction; descriptive keyword aliases bind the second positional slot and may not be combined."),
    native_call(NativeModule::Namespace("semantic."), "cluster", 1, Some(2), &[("subject", ArgDomain::Any), ("threshold", ArgDomain::Any)], KeywordPolicy::Only(&["threshold"]), ReturnKind::Any, &["model.embed"], "semantic.cluster(\"x\")", "Apply semantic cluster with an optional positional or threshold= option."),
    native_call(NativeModule::Namespace("semantic."), "dedup", 1, Some(2), &[("subject", ArgDomain::Any), ("threshold", ArgDomain::Any)], KeywordPolicy::Only(&["threshold"]), ReturnKind::Any, &["model.embed"], "semantic.dedup(\"x\")", "Apply semantic dedup with an optional positional or threshold= option."),
    native_call(NativeModule::Namespace("semantic."), "translate", 1, Some(2), &[("subject", ArgDomain::Any), ("to", ArgDomain::Any)], KeywordPolicy::Only(&["to"]), ReturnKind::Any, &["model.invoke"], "semantic.translate(\"x\")", "Apply semantic translate with an optional positional or to= option."),
    native_call(NativeModule::Namespace("semantic."), "choose", 1, Some(2), &[("subject", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["options", "by", "criteria", "instruction", "pattern", "question"], slots: &[("options", 1), ("by", 2), ("criteria", 2), ("instruction", 2), ("pattern", 2), ("question", 2)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.choose(\"x\")", "Choose from positional or options= candidates using one optional keyword instruction."),
    native_call(NativeModule::Namespace("semantic."), "classify", 1, Some(2), &[("subject", ArgDomain::Any), ("options", ArgDomain::Any)], KeywordPolicy::Bound { allowed: &["options", "by", "criteria", "instruction", "pattern", "question"], slots: &[("options", 1), ("by", 2), ("criteria", 2), ("instruction", 2), ("pattern", 2), ("question", 2)], required: &[] }, ReturnKind::Any, &["model.invoke"], "semantic.classify(\"x\")", "Classify into positional or options= candidates using one optional keyword instruction."),
    native_call(NativeModule::Namespace("semantic."), "combine", 2, Some(2), &[("subject", ArgDomain::Any), ("other", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "semantic.combine(\"x\", \"x\")", "Compare or combine two positional semantic subjects; no ignored instruction keywords."),
    native_call(NativeModule::Namespace("semantic."), "similar", 2, Some(2), &[("subject", ArgDomain::Any), ("other", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["model.embed"], "semantic.similar(\"x\", \"x\")", "Compare or combine two positional semantic subjects; no ignored instruction keywords."),
    native_call(NativeModule::Namespace("config."), "get", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.get(\"x\")", "Native config.get operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "model", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.model(\"x\")", "Native config.model operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "has", 1, Some(1), &[("key", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.has(\"x\")", "Native config.has operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "temperature", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.temperature()", "Native config.temperature operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "all", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.all()", "Native config.all operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "set", 2, Some(2), &[("key", ArgDomain::Any), ("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.set(\"x\", \"x\")", "Native config.set operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "reload", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.reload()", "Native config.reload operation; positional arguments only."),
    native_call(NativeModule::Namespace("config."), "watch", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Any, &["config.read"], "config.watch()", "Native config.watch operation; positional arguments only."),
    native_call(NativeModule::Namespace("observe."), "record", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.record()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "export", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.export()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "emit", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.emit()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "metric", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.metric()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "gauge", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.gauge()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "counter", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.counter()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "histogram", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.histogram()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "span", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.span()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "trace", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.trace()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "log", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.log()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "event", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.event()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("observe."), "flush", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "observe.flush()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("simulation."), "transition", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "simulation.transition()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("simulation."), "replay", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "simulation.replay()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("simulation."), "branch", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "simulation.branch()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("simulation."), "shrink", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "simulation.shrink()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("event."), "emit", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["event.emit"], "event.emit()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("event."), "subscribe", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["event.emit"], "event.subscribe()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("event."), "publish", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["event.emit"], "event.publish()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("event."), "dispatch", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["event.emit"], "event.dispatch()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("event."), "send", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["event.emit"], "event.send()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "install", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.install()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "remove", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.remove()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "uninstall", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.uninstall()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "list", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.list()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "add", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.add()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "update", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.update()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "upgrade", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.upgrade()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    native_call(NativeModule::Namespace("package."), "search", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["package.install"], "package.search()", "Journal this operation with all supplied positional detail values; keywords are not supported."),
    NativeSignature {
        kind: MemberKind::Constant,
        ..native_call(NativeModule::Namespace("Truth."), "false", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.false", "Explicit false three-valued truth.")
    },
    NativeSignature {
        kind: MemberKind::Constant,
        ..native_call(NativeModule::Namespace("Truth."), "true", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.true", "Explicit true three-valued truth.")
    },
    native_call(NativeModule::Namespace("Truth."), "unknown", 0, Some(1), &[("reason", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.unknown(\"reason\")", "Native Truth.unknown operation; positional arguments only."),
    native_call(NativeModule::Namespace("Truth."), "not", 1, Some(1), &[("value", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.not(true)", "Native Truth.not operation; positional arguments only."),
    native_call(NativeModule::Namespace("Truth."), "and", 2, Some(2), &[("left", ArgDomain::Any), ("right", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.and(true, false)", "Native Truth.and operation; positional arguments only."),
    native_call(NativeModule::Namespace("Truth."), "or", 2, Some(2), &[("left", ArgDomain::Any), ("right", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.or(true, false)", "Native Truth.or operation; positional arguments only."),
    native_call(NativeModule::Namespace("Truth."), "xor", 2, Some(2), &[("left", ArgDomain::Any), ("right", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.xor(true, false)", "Native Truth.xor operation; positional arguments only."),
    native_call(NativeModule::Namespace("Truth."), "implies", 2, Some(2), &[("left", ArgDomain::Any), ("right", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.implies(true, false)", "Native Truth.implies operation; positional arguments only."),
    native_call(NativeModule::Namespace("Truth."), "iff", 2, Some(2), &[("left", ArgDomain::Any), ("right", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Truth, &[], "Truth.iff(true, false)", "Native Truth.iff operation; positional arguments only."),
    native_call(NativeModule::Namespace("net."), "request", 1, Some(1), &[("options", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["net.connect"], "net.request({\"url\": net_url, \"method\": \"GET\", \"timeout_ms\": 1000})", "Request from one positional options dictionary containing url/method/body/headers/timeout_ms; no keywords are forwarded."),
    native_call(NativeModule::Namespace("Agent."), "build", 2, Some(2), &[("spec", ArgDomain::Any), ("under", ArgDomain::Any)], KeywordPolicy::Only(&["under"]), ReturnKind::Any, &[], "Agent.build(spec, under=envelope)", "Admit an AgentSpec under one positional or keyword AgentEnvelope."),
    // ---- ambient native calls: positional-only unless options are applied ----
    free("len", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "len([1, 2])", "Length of a supported sequence, dictionary, set, or embedding."),
    free("abs", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::MatchInput, &[], "abs(-2)", "Absolute value of a numeric scalar or tensor."),
    free("max_abs", 1, None, ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "max_abs(1, -3)", "Largest absolute magnitude over one or more numeric scalars or tensors."),
    free("clamp", 3, Some(3), &[("value", ArgDomain::Any), ("lower", ArgDomain::Any), ("upper", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::MatchInput, &[], "clamp(3, 0, 2)", "Clamp a value between compatible lower and upper bounds."),
    free("range", 1, Some(2), &[("start_or_stop", ArgDomain::Int), ("stop", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::IntList, &[], "range(1, 4)", "Materialized unit-step integer range; one stop or two start/stop bounds."),
    free("round", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "round(2.5)", "Nearest integer, ties to even."),
    free("floor", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "floor(2.5)", "Floor a numeric scalar."),
    free("ceil", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "ceil(2.5)", "Ceiling of a numeric scalar."),
    free("hash", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "hash(\"sema\")", "Stable nonnegative hash under dictionary-key identity."),
    free("sorted", 1, Some(1), &[("values", ArgDomain::Any)], KeywordPolicy::Only(&["key", "reverse"]), ReturnKind::Any, &[], "sorted([3, 1, 2], reverse=true)", "Stable sorted copy with an optional callback key and boolean reverse."),
    free("sort_by_score_desc", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "sort_by_score_desc([])", "Stable descending score order, with ascending id tie breaking."),
    free("unique", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "unique([1, 1, 2])", "Keep first occurrences by value equality."),
    free("tokens", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "tokens(\"hello\")", "Count tokens with the configured tokenizer or the documented byte estimator."),
    free("words", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "words(\"Hello world\")", "Lowercased maximal word runs."),
    free("int", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "int(\"12\")", "Convert a scalar to an exact integer; no input gives zero."),
    free("Int", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "Int(12.5)", "Convert a scalar to an exact integer; no input gives zero."),
    free("i64", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "i64(12)", "Two's-complement signed 64-bit narrowing."),
    free("i32", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "i32(12)", "Two's-complement signed 32-bit narrowing."),
    free("i16", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "i16(12)", "Two's-complement signed 16-bit narrowing."),
    free("i8", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "i8(200)", "Two's-complement signed 8-bit narrowing."),
    free("u64", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "u64(12)", "Unsigned 64-bit narrowing."),
    free("u32", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "u32(12)", "Unsigned 32-bit narrowing."),
    free("u16", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "u16(12)", "Unsigned 16-bit narrowing."),
    free("u8", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "u8(300)", "Unsigned 8-bit narrowing."),
    free("float", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Float, &[], "float(2)", "Convert to f64; no input gives zero."),
    free("f64", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Float, &[], "f64(2)", "Convert to f64; no input gives zero."),
    free("f32", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Float, &[], "f32(0.1)", "Round through the f32 format."),
    free("f16", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Float, &[], "f16(0.1)", "Round through the f16 format."),
    free("bf16", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Float, &[], "bf16(0.1)", "Round through the bf16 format."),
    free("f8", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Float, &[], "f8(0.1)", "Round through the bounded f8 format."),
    free("str", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &[], "str(12)", "Display-coerce one value; no input gives empty text."),
    free("bool", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Bool, &[], "bool(1)", "Checked truth conversion; no input gives false."),
    free("enumerate", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "enumerate([4, 5])", "Pair sequence values with zero-based indices."),
    free("zip", 0, None, &[("sequences", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "zip([1, 2], [3])", "Zip positional sequences through the shortest length."),
    free("reversed", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "reversed([1, 2])", "Return a reversed sequence copy."),
    free("map", 2, Some(2), &[("callback", ArgDomain::Callable), ("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "map(lambda x: x + 1, [1, 2])", "Apply a callback to every sequence element, preserving tensor shape."),
    free("filter", 2, Some(2), &[("callback", ArgDomain::Callable), ("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "filter(lambda x: x > 0, [-1, 2])", "Keep elements passing a checked callback predicate."),
    free("print", 0, None, &[("values", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "print(\"hello\")", "Print space-separated values followed by a newline; sep/end options are not supported."),
    free("list", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "list((1, 2))", "Materialize one sequence, or construct an empty list."),
    free("dict", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "dict([(\"x\", 1)])", "Construct a dictionary from key/value pairs, or an empty dictionary."),
    free("bytes", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "bytes([65, 66])", "Construct immutable bytes from bytes or exact byte integers."),
    free("Some", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "Some(1)", "Construct a present Option value."),
    free("Ok", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "Ok(1)", "Construct a successful Result."),
    free("Err", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "Err(\"failure\")", "Construct a failed Result."),
    free("call", 1, Some(2), &[("callable", ArgDomain::Callable), ("arguments", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "call(lambda: 1)", "Invoke a callable with an optional positional argument list."),
    free("trace", 0, Some(1), &[("error", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "trace()", "Capture the most recent error, optionally replacing it with an explicit error."),
    free("option", 1, Some(1), &[("name", ArgDomain::StrictText)], KeywordPolicy::Only(&["default"]), ReturnKind::Any, &[], "option(\"--count\", default=2)", "Read a typed program argument with an optional default."),
    free("flag", 1, Some(1), &[("name", ArgDomain::StrictText)], KeywordPolicy::Rejected, ReturnKind::Bool, &[], "flag(\"--verbose\")", "Read a boolean program flag."),
    free("generate", 1, Some(2), &[("prompt", ArgDomain::Any), ("max_tokens", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::Text, &["model.invoke"], "generate(\"hello\", 8)", "Generate text with an optional positional output-token cap."),
    free("generate_stream", 1, Some(2), &[("prompt", ArgDomain::Any), ("max_tokens", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "generate_stream(\"hello\", 8)", "Stream generation chunks with a positional output-token cap."),
    free("generate_batch", 1, Some(2), &[("prompts", ArgDomain::Any), ("max_tokens", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "generate_batch([\"hello\"], 8)", "Generate an ordered batch with a positional output-token cap."),
    free("transcribe", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &["model.invoke"], "transcribe(\"audio.wav\")", "Transcribe an audio input through the configured provider."),
    free("transcribe_stream", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["model.invoke"], "transcribe_stream(\"audio.wav\")", "Stream audio transcript segments."),
    free("caption", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &["model.invoke"], "caption(\"image.png\")", "Caption one image through the configured provider."),
    free("ocr", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &["model.invoke"], "ocr(\"image.png\")", "Recognize text in one image."),
    free("vqa", 2, Some(2), &[("image", ArgDomain::Any), ("question", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Text, &["model.invoke"], "vqa(\"image.png\", \"What is shown?\")", "Answer one question about an image."),
    free("image", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "image(\"image.png\")", "Construct an image content part."),
    free("audio", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "audio(\"audio.wav\")", "Construct an audio content part."),
    free("attachment", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "attachment(\"file.txt\")", "Construct a file content part."),
    free("attach", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "attach(\"file.txt\")", "Construct a file content part."),
    free("content_text", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "content_text(\"hello\")", "Construct a text content part."),
    free("message", 2, Some(2), &[("role", ArgDomain::Any), ("parts", ArgDomain::Any)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "message(\"user\", [\"hello\"])", "Construct a role-tagged message with content parts."),
    free("compose", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "compose([message(\"user\", [\"hello\"])])", "Compose messages, resolving modalities only after argument validation."),
    free("compile", 1, Some(2), &[("source", ArgDomain::StrictText), ("under", ArgDomain::Any)], KeywordPolicy::Only(&["sandbox", "under"]), ReturnKind::Any, &[], "compile(\"def f() -> int !{}:\\n    return 1\\n\")", "Admit staged source with sandbox and agent-envelope options."),
    free("signal", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "signal[int](\"approval\")", "Signal construction requires an explicit payload type."),
    free("file_sha256", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &["fs.read"], "file_sha256(\"sema.toml\")", "SHA-256 of a confined project file."),
    free("json_read", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "json_read(\"data.json\")", "Read and decode a confined JSON file."),
    free("json_decode", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "json_decode(\"{}\")", "Decode a JSON string."),
    free("json_encode", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &[], "json_encode([1])", "Encode a value as JSON."),
    free("toml_read", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["fs.read"], "toml_read(\"sema.toml\")", "Read and decode a confined TOML file."),
    free("toml_decode", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &[], "toml_decode(\"x = 1\")", "Decode a TOML string."),
    free("sha256_value", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &[], "sha256_value(\"hello\")", "Hash text or bytes."),
    free("sha256_json_value", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &[], "sha256_json_value([1])", "Hash a JSON encoding."),
    free("sha256_file", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &["fs.read"], "sha256_file(\"sema.toml\")", "Hash a confined project file."),
    free("base64_decode_bytes", 3, Some(3), &[("payload", ArgDomain::StrictText), ("expected_sha256", ArgDomain::StrictText), ("max_items", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "base64_decode_bytes(\"\", \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\", 0)", "Decode bounded base64 byte integers with a checked digest."),
    free("base64_decode_u16_le", 3, Some(3), &[("payload", ArgDomain::StrictText), ("expected_sha256", ArgDomain::StrictText), ("max_items", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "base64_decode_u16_le(\"\", \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\", 0)", "Decode bounded little-endian u16 values with a checked digest."),
    free("base64_decode_f32_le", 3, Some(3), &[("payload", ArgDomain::StrictText), ("expected_sha256", ArgDomain::StrictText), ("max_items", ArgDomain::Int)], KeywordPolicy::Rejected, ReturnKind::Any, &[], "base64_decode_f32_le(\"\", \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\", 0)", "Decode bounded finite little-endian f32 values with a checked digest."),
    free("hash_text", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &[], "hash_text(\"hello\")", "Short deterministic text digest."),
    free("hash_int", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::ExactInt, &[], "hash_int(\"hello\")", "Nonnegative FNV-1a text hash."),
    free("slug", 1, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Text, &[], "slug(\"Hello world\")", "Hyphen-joined lowercase word runs."),
    free("statistical", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "statistical()", "Verification marker; takes no call arguments."),
    free("best_effort", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "best_effort()", "Verification marker; takes no call arguments."),
    free("proved", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "proved()", "Verification marker; takes no call arguments."),
    free("checked", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "checked()", "Verification marker; takes no call arguments."),
    free("conformal_martingale", 0, Some(0), &[], KeywordPolicy::Rejected, ReturnKind::Text, &[], "conformal_martingale()", "Monitor marker; takes no call arguments."),
    free("alert", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "alert(\"notice\")", "Journal an optional detail value."),
    free("quarantine", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "quarantine(\"notice\")", "Journal an optional detail value."),
    free("publish", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "publish(\"notice\")", "Journal an optional detail value."),
    free("replay", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "replay(\"notice\")", "Journal an optional detail value."),
    free("degrade", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "degrade(\"notice\")", "Journal an optional detail value."),
    free("sample", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "sample(\"notice\")", "Journal an optional detail value."),
    free("ring", 0, Some(1), ANY_VALUE, KeywordPolicy::Rejected, ReturnKind::Any, &["observe.record"], "ring(\"notice\")", "Journal an optional detail value."),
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
    // ---- math: native kernels (§5.28 "Native kernels") ----
    NativeSignature {
        module: NativeModule::Math,
        name: "kernel",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "kernel",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("equation", ArgDomain::Callable)],
        keywords: KeywordPolicy::Rejected,
        domain: "an f64-lane equation (every parameter `f64` or `Vec[f64]`) whose body stays inside the kernel fragment",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Introspection,
        effects: &[],
        example: "math.kernel(kernel_probe)",
        doc: "Compile an equation to native code now and return it; an equation outside the kernel fragment is a KernelError (reported statically by `sema check`). Kernel-able equations run natively either way, bit-identical to interpretation.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "kernel_batch_f32",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "kernel",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("equation", ArgDomain::Callable), ("rows", ArgDomain::List)],
        keywords: KeywordPolicy::Rejected,
        domain: "macOS Metal; scalar-input native equation; nonempty finite numeric rows explicitly rounded to f32; at most 2^20 rows and 64MiB input/output buffers; no CPU fallback",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Introspection,
        effects: &["clock.read"],
        example: "math.kernel_batch_f32(kernel_probe, [[0.25]])",
        doc: "Run a bounded equation batch on Metal with explicit approximate f32 semantics; return values plus actual device, timing and buffer metrics. Does not alter the CPU-f64 kernel contract or certify physical accuracy.",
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
        returns: ReturnKind::RationalOrTensor,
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
    equation_constant("π", ReturnKind::Float, "π", "Unicode equation alias of pi."),
    equation_constant("ℯ", ReturnKind::Float, "ℯ", "Unicode equation alias of e."),
    equation_constant("τ", ReturnKind::Float, "τ", "Unicode equation alias of tau."),
    equation_constant("imaginary_unit", ReturnKind::ComplexAwareScalar, "imaginary_unit", "Finite complex unit i."),
    equation_constant("ⅈ", ReturnKind::ComplexAwareScalar, "ⅈ", "Unicode equation alias of imaginary_unit."),
    equation_constant("infinity", ReturnKind::Float, "infinity", "Named equation alias of positive infinity."),
    equation_constant("∞", ReturnKind::Float, "∞", "Mathematical positive-infinity literal."),
    equation_elementary_unary("exp", "exp(1.0)"),
    equation_elementary_unary("expm1", "expm1(0.25)"),
    equation_elementary_unary("log", "log(e)"),
    equation_elementary_unary("ln", "ln(e)"),
    equation_elementary_unary("log1p", "log1p(0.25)"),
    equation_elementary_unary("log2", "log2(8.0)"),
    equation_elementary_unary("log10", "log10(100.0)"),
    equation_elementary_unary("sin", "sin(pi / 2.0)"),
    equation_elementary_unary("cos", "cos(0.0)"),
    equation_elementary_unary("tan", "tan(0.0)"),
    equation_elementary_unary("asin", "asin(0.5)"),
    equation_elementary_unary("acos", "acos(0.5)"),
    equation_elementary_unary("atan", "atan(1.0)"),
    equation_elementary_binary("atan2", "atan2(1.0, 1.0)"),
    equation_elementary_unary("sinh", "sinh(0.5)"),
    equation_elementary_unary("cosh", "cosh(0.5)"),
    equation_elementary_unary("tanh", "tanh(0.5)"),
    equation_elementary_unary("asinh", "asinh(0.5)"),
    equation_elementary_unary("acosh", "acosh(2.0)"),
    equation_elementary_unary("atanh", "atanh(0.5)"),
    equation_elementary_binary("hypot", "hypot(3.0, 4.0)"),
    equation_elementary_unary("degrees", "degrees(pi)"),
    equation_elementary_unary("radians", "radians(180.0)"),
    // ---- free builtins: exact rational constructors ----
    rational_ctor("QQ", "QQ(1, 3)"),
    rational_ctor("Rational", "Rational(2, 4)"),
    rational_ctor("rational", "rational(0.5)"),
    rational_ctor("to_QQ", "to_QQ(0.5)"),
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
        "dimension",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "physical quantity or supported SI unit spelling",
        ReturnKind::IntList,
        ShapeBehavior::Discrete,
        "dimension(Quantity(2.0, \"N\"))",
        "Return SI exponents in length, mass, time, current, temperature, amount, luminous-intensity order.",
    ),
    domain_builtin(
        "dimension_check",
        Arity { min: 2, max: Some(2) },
        &[("left", ArgDomain::Any), ("right", ArgDomain::Any)],
        "two physical quantities or supported SI unit spellings",
        ReturnKind::Bool,
        ShapeBehavior::Discrete,
        "dimension_check(\"J\", Quantity(1.0, \"N\") * Quantity(1.0, \"m\"))",
        "Decide exact equality of two seven-axis SI dimension vectors.",
    ),
    domain_builtin(
        "simplify_unit",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "physical quantity or supported SI unit spelling",
        ReturnKind::Text,
        ShapeBehavior::Discrete,
        "simplify_unit(Quantity(1.0, \"N\") * Quantity(1.0, \"m\"))",
        "Return a deterministic coherent SI spelling accepted by the quantity constructor.",
    ),
    domain_builtin(
        "base_units",
        Arity { min: 0, max: Some(0) },
        &[],
        "no arguments",
        ReturnKind::Any,
        ShapeBehavior::Discrete,
        "base_units()",
        "Return the seven supported SI base-unit dimension vectors.",
    ),
    domain_builtin(
        "derived_units",
        Arity { min: 0, max: Some(0) },
        &[],
        "no arguments",
        ReturnKind::Any,
        ShapeBehavior::Discrete,
        "derived_units()",
        "Return the curated coherent SI derived-unit dimension vectors.",
    ),
    domain_builtin(
        "unit_prefix",
        Arity { min: 1, max: Some(1) },
        &[("prefix", ArgDomain::StrictText)],
        "one explicit SI decimal prefix from quecto through quetta",
        ReturnKind::Float,
        ShapeBehavior::ScalarOnly,
        "unit_prefix(\"k\")",
        "Return the finite f64 decimal scale for an SI prefix.",
    ),
    domain_builtin(
        "quantity_uncertainty",
        Arity { min: 2, max: Some(2) },
        &[("center", ArgDomain::Any), ("uncertainty", ArgDomain::Any)],
        "two dimension-compatible finite quantities; uncertainty magnitude is interpreted as absolute",
        ReturnKind::QuantityPair,
        ShapeBehavior::Discrete,
        "quantity_uncertainty(Quantity(10.0, \"m\"), Quantity(0.1, \"m\"))",
        "Return closed lower and upper quantity bounds without inventing a distribution.",
    ),
    domain_builtin(
        "physical_constant",
        Arity { min: 1, max: Some(1) },
        &[("name", ArgDomain::StrictText)],
        "one CODATA 2018 constant name from `std.units`: c_light, h_planck, hbar, e_charge, k_B, N_A, R, F_faraday, epsilon_0, mu_0, G_newton, m_e, m_p, m_u, g_n",
        ReturnKind::Domain("quantity"),
        ShapeBehavior::Constructor,
        "physical_constant(\"c_light\")",
        "Return the CODATA 2018 finite-f64 SI value and dimensions (printing in the constant's unit); this is not uncertainty-bearing evidence.",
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
    domain_builtin(
        "machine_int",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "exact integral value representable by signed i64; fractional and out-of-range inputs fail typed",
        ReturnKind::ExactInt,
        ShapeBehavior::Constructor,
        "machine_int(42)",
        "Explicit checked conversion to the bounded machine-integer lane.",
    ),
    domain_builtin(
        "to_machine_int",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "exact integral value representable by signed i64; fractional and out-of-range inputs fail typed",
        ReturnKind::ExactInt,
        ShapeBehavior::Constructor,
        "to_machine_int(QQ(42, 1))",
        "Explicit checked conversion to the bounded machine-integer lane.",
    ),
    domain_builtin(
        "ZZ",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "exact integral number or integer text under the 16,384-bit value ceiling; no truncation",
        ReturnKind::ExactInt,
        ShapeBehavior::Constructor,
        "ZZ(\"12345678901234567890\")",
        "Construct Sema's canonical arbitrary-precision integer lane.",
    ),
    domain_builtin(
        "BigInt",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "exact integral number or integer text under the 16,384-bit value ceiling; no truncation",
        ReturnKind::ExactInt,
        ShapeBehavior::Constructor,
        "BigInt(\"12345678901234567890\")",
        "Alias for the checked ZZ constructor.",
    ),
    domain_builtin(
        "to_ZZ",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "exact integral number or integer text under the 16,384-bit value ceiling; no truncation",
        ReturnKind::ExactInt,
        ShapeBehavior::Constructor,
        "to_ZZ(QQ(9, 1))",
        "Explicit lossless conversion to the canonical exact-integer lane.",
    ),
    domain_builtin(
        "Real",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "value explicitly convertible to a finite IEEE-754 f64",
        ReturnKind::Float,
        ShapeBehavior::Constructor,
        "Real(QQ(1, 2))",
        "Explicit finite-f64 real constructor.",
    ),
    domain_builtin(
        "to_real",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "value explicitly convertible to a finite IEEE-754 f64",
        ReturnKind::Float,
        ShapeBehavior::Constructor,
        "to_real(QQ(1, 2))",
        "Explicit finite-f64 conversion; overflow and non-finite results fail typed.",
    ),
    domain_builtin(
        "Complex",
        Arity { min: 0, max: Some(2) },
        &[("real", ArgDomain::Number), ("imag", ArgDomain::Number)],
        "zero to two finite f64-representable real components, or one complex value",
        ReturnKind::Domain("complex"),
        ShapeBehavior::Constructor,
        "Complex(1.0, -2.0)",
        "Uppercase alias for the checked complex constructor.",
    ),
    domain_builtin(
        "to_complex",
        Arity { min: 1, max: Some(2) },
        &[("real", ArgDomain::Number), ("imag", ArgDomain::Number)],
        "one finite numeric/complex value or two finite f64-representable components",
        ReturnKind::Domain("complex"),
        ShapeBehavior::Constructor,
        "to_complex(1.0, -2.0)",
        "Explicit conversion to the checked complex domain.",
    ),
    domain_builtin(
        "Interval",
        Arity { min: 1, max: Some(2) },
        &[("lower", ArgDomain::Number), ("upper", ArgDomain::Number)],
        "one finite real point or two ordered finite f64-representable endpoints",
        ReturnKind::Domain("interval"),
        ShapeBehavior::Constructor,
        "Interval(-0.1, 0.1)",
        "Uppercase alias for the outward-rounded interval constructor.",
    ),
    domain_builtin(
        "to_interval",
        Arity { min: 1, max: Some(2) },
        &[("lower", ArgDomain::Number), ("upper", ArgDomain::Number)],
        "one finite real point or two ordered finite f64-representable endpoints",
        ReturnKind::Domain("interval"),
        ShapeBehavior::Constructor,
        "to_interval(1.0)",
        "Explicit conversion to a checked closed interval.",
    ),
    domain_builtin(
        "Quaternion",
        Arity { min: 0, max: Some(4) },
        &[
            ("w", ArgDomain::Number),
            ("x", ArgDomain::Number),
            ("y", ArgDomain::Number),
            ("z", ArgDomain::Number),
        ],
        "zero to four finite f64-representable Hamilton components, or one quaternion",
        ReturnKind::Domain("quaternion"),
        ShapeBehavior::Constructor,
        "Quaternion(1.0, 0.0, 0.0, 0.0)",
        "Uppercase alias for the checked Hamilton quaternion constructor.",
    ),
    domain_builtin(
        "to_quaternion",
        Arity { min: 1, max: Some(4) },
        &[
            ("w", ArgDomain::Number),
            ("x", ArgDomain::Number),
            ("y", ArgDomain::Number),
            ("z", ArgDomain::Number),
        ],
        "one quaternion or one to four finite f64-representable Hamilton components",
        ReturnKind::Domain("quaternion"),
        ShapeBehavior::Constructor,
        "to_quaternion(1.0)",
        "Explicit conversion to the checked quaternion domain.",
    ),
    domain_builtin(
        "to_modular",
        Arity { min: 2, max: Some(2) },
        &[("value", ArgDomain::Int), ("modulus", ArgDomain::Int)],
        "exact integer value and modulus in 2..=2^63",
        ReturnKind::Domain("modint"),
        ShapeBehavior::Constructor,
        "to_modular(10, 7)",
        "Explicit conversion to the canonical modular-integer domain.",
    ),
    NativeSignature {
        module: NativeModule::Builtin,
        name: "Decimal",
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
        example: "Decimal(\"1.25\", precision=28)",
        doc: "Uppercase alias for the exact decimal constructor.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "to_decimal",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("value", ArgDomain::Any)],
        keywords: KeywordPolicy::Only(&["precision", "rounding"]),
        domain: "decimal string, exact integer, or decimal value with an explicit bounded arithmetic context",
        returns: ReturnKind::Domain("decimal"),
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "to_decimal(\"1.25\", precision=28)",
        doc: "Explicit conversion to the bounded exact-decimal domain.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "DenseTensor",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("data", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["dtype"]),
        domain: "uniform bounded rectangular nested numeric/bool data or an existing dense Tensor",
        returns: ReturnKind::Tensor,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "DenseTensor([[1.0, 2.0]])",
        doc: "Explicit dense-tensor constructor.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "to_dense_tensor",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(1) },
        params: &[("data", ArgDomain::TensorLike)],
        keywords: KeywordPolicy::Only(&["dtype"]),
        domain: "uniform bounded rectangular nested numeric/bool data or an existing dense Tensor",
        returns: ReturnKind::Tensor,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "to_dense_tensor([1.0, 2.0])",
        doc: "Explicit checked conversion to a dense Tensor.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "SparseTensor",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(5) },
        params: &[
            ("value_or_rows", ArgDomain::Any),
            ("cols", ArgDomain::Int),
            ("row_indices", ArgDomain::ExactIntIterable),
            ("col_indices", ArgDomain::ExactIntIterable),
            ("values", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "one existing SparseMatrix, or five validated finite COO constructor arguments",
        returns: ReturnKind::SparseMatrixRecord,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "SparseTensor(2, 2, [0, 1], [0, 1], [1.0, 2.0])",
        doc: "Explicit sparse-tensor constructor retaining canonical CSR storage.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "to_sparse_tensor",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "domain",
        arity: Arity { min: 1, max: Some(5) },
        params: &[
            ("value_or_rows", ArgDomain::Any),
            ("cols", ArgDomain::Int),
            ("row_indices", ArgDomain::ExactIntIterable),
            ("col_indices", ArgDomain::ExactIntIterable),
            ("values", ArgDomain::NumericIterable),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "one existing SparseMatrix, or five validated finite COO constructor arguments",
        returns: ReturnKind::SparseMatrixRecord,
        shape: ShapeBehavior::Constructor,
        effects: &[],
        example: "to_sparse_tensor(sparse(1, 1, [0], [0], [1.0]))",
        doc: "Explicit sparse conversion; no implicit dense-to-sparse threshold is guessed.",
    },
    domain_builtin(
        "domain_of",
        Arity { min: 1, max: Some(1) },
        &[("value", ArgDomain::Any)],
        "one runtime value",
        ReturnKind::Text,
        ShapeBehavior::ScalarOnly,
        "domain_of(QQ(1, 3))",
        "Return the canonical observable scientific domain name.",
    ),
    domain_predicate("is_integer", "is_integer(QQ(4, 2))", "Decide exact mathematical integrality without truncation."),
    domain_predicate("is_rational", "is_rational(0.5)", "Decide whether a bounded scalar has an exact rational value."),
    domain_predicate("is_decimal", "is_decimal(decimal(\"1.25\"))", "Test membership in the exact-decimal runtime domain."),
    domain_predicate("is_algebraic", "is_algebraic(Algebraic([-2, 0, 1], 1, 2))", "Test membership in the certified algebraic-real runtime domain."),
    domain_predicate("is_real", "is_real(complex(1.0, 0.0))", "Decide whether a scalar value lies on the real axis."),
    domain_predicate("is_complex", "is_complex(complex(1.0, 2.0))", "Test membership in the explicit complex runtime domain."),
    domain_predicate("is_finite", "is_finite(tensor([1.0, 2.0]))", "Decide whether every represented numeric component is finite."),
    domain_predicate("is_nan", "is_nan(math.nan)", "Detect NaN in a scalar or dense/sparse tensor payload."),
    domain_predicate("is_infinite", "is_infinite(math.inf)", "Detect infinity in a scalar or dense/sparse tensor payload."),
    domain_predicate("is_exact", "is_exact(QQ(1, 3))", "Test membership in an exact or explicit enclosure domain."),
    domain_predicate("is_symbolic", "is_symbolic(None)", "Test whether a runtime value is a symbolic equation object."),
    domain_predicate("is_tensor", "is_tensor(tensor([1.0]))", "Test dense or sparse tensor membership."),
    domain_predicate("is_quantity", "is_quantity(Quantity(1.0, \"m\"))", "Test physical-quantity domain membership."),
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
        &[("specification", ArgDomain::StrictText), ("left", ArgDomain::Any), ("right", ArgDomain::Any)],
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
        returns: ReturnKind::RationalOrTensor,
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
    // ---- SMT: checked native proof certificates + external decisions ----
    NativeSignature {
        module: NativeModule::Smt,
        name: "solve",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "formal",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("claim", ArgDomain::StrictText), ("logic", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "one UTF-8 equation-language claim up to 64 KiB in the bounded quantifier-free linear fragment and the exact literal theory QF_LIA or QF_LRA; at most 20,000 AST nodes, depth 256, 64 variables, 1 MiB script/output, 5 s solver soft timeout, and 31 s host deadline; the configured Z3 executable is resource-gated before version probing",
        returns: ReturnKind::Domain("SmtResult"),
        shape: ShapeBehavior::SetLogic,
        effects: &["proc.run"],
        example: "smt.solve(\"\\\"x\\\" < \\\"y\\\" implies \\\"x\\\" + 1 <= \\\"y\\\"\", \"QF_LIA\")",
        doc: "Request a bounded external SMT decision. Exact counterexamples are independently replayed; unsat remains digest-bound unverified solver evidence and never becomes Proved.",
    },
    NativeSignature {
        module: NativeModule::Smt,
        name: "check",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "formal",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("claim", ArgDomain::StrictText), ("logic", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "the same bounded QF_LIA/QF_LRA claim, solver, resource, size, variable, and timeout contract as smt.solve",
        returns: ReturnKind::Domain("SmtResult"),
        shape: ShapeBehavior::SetLogic,
        effects: &["proc.run"],
        example: "smt.check(\"\\\"x\\\" < \\\"y\\\" implies \\\"x\\\" + 1 <= \\\"y\\\"\", \"QF_LRA\")",
        doc: "Produce and integrity-check replayable solver evidence. A checked counterexample disproves the claim; external unsat is explicitly unverified until an independent proof object exists.",
    },
    NativeSignature {
        module: NativeModule::Smt,
        name: "prove",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "formal",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("claim", ArgDomain::StrictText), ("logic", ArgDomain::StrictText)],
        keywords: KeywordPolicy::Rejected,
        domain: "one UTF-8 equation-language QF_LIA/QF_LRA claim up to 64 KiB; exact linear normalization followed by exhaustive replay of at most 4,096 formula nodes and all valuations of at most 12 independent normalized atoms; returns typed Unknown outside this deliberately bounded proof calculus and never invokes an external solver",
        returns: ReturnKind::Domain("SmtResult"),
        shape: ShapeBehavior::SetLogic,
        effects: &[],
        example: "smt.prove(\"\\\"x\\\" < 0 or \\\"x\\\" >= 0\", \"QF_LRA\")",
        doc: "Produce an immutable sema.smt-proof/v1 object only after solver-independent exhaustive native replay. Proved results bind the canonical negated obligation, theory, kernel, atom set, assignment count, single-assertion unsat core, and proof reference.",
    },
    NativeSignature {
        module: NativeModule::Smt,
        name: "verify",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "formal",
        arity: Arity { min: 2, max: Some(2) },
        params: &[("claim", ArgDomain::StrictText), ("proof", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "one UTF-8 equation-language claim up to 64 KiB plus an exact sema.smt-proof/v1 SmtProofObject; the proof-carried QF_LIA/QF_LRA theory, every identity field, canonical obligation, atom valuation, and native unsat core are re-derived; malformed objects fail typed and rejected proofs remain unaccepted",
        returns: ReturnKind::Domain("SmtResult"),
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example: "smt.verify(\"\\\"x\\\" = \\\"x\\\"\", smt.prove(\"\\\"x\\\" = \\\"x\\\"\", \"QF_LIA\").proof_object)",
        doc: "Replay a checked SMT proof against the caller-supplied claim and return a fresh immutable authenticated SmtResult. This API never trusts Z3 output, nominal type names, or a proof_ref without re-running the bounded native proof calculus.",
    },
    // ---- CAS: pinned broad external symbolic producer (never a proof) ----
    cas_op(
        "simplify",
        &[("source", ArgDomain::StrictText)],
        1,
        "cas.simplify(\"sin(x)^2 + cos(x)^2\")",
        "Simplify an allowlisted mathematical expression with pinned SymPy and return immutable, digest-bound, explicitly unverified CasResult evidence.",
    ),
    cas_op(
        "expand",
        &[("source", ArgDomain::StrictText)],
        1,
        "cas.expand(\"(x + y)^4\")",
        "Expand products and powers through the bounded external CAS worker.",
    ),
    cas_op(
        "factor",
        &[("source", ArgDomain::StrictText)],
        1,
        "cas.factor(\"x^4 - 1\")",
        "Factor a symbolic expression over SymPy's inferred domain; output remains unverified.",
    ),
    cas_op(
        "cancel",
        &[("source", ArgDomain::StrictText)],
        1,
        "cas.cancel(\"(x^2 - 1) / (x - 1)\")",
        "Cancel common rational-expression factors without claiming the omitted domain conditions are proved.",
    ),
    cas_op(
        "together",
        &[("source", ArgDomain::StrictText)],
        1,
        "cas.together(\"1/x + 1/y\")",
        "Combine rational terms over a common denominator.",
    ),
    cas_op(
        "differentiate",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
        ],
        2,
        "cas.differentiate(\"exp(x) * sin(x)\", \"x\")",
        "Differentiate a broad elementary or special-function expression with respect to one named symbol.",
    ),
    cas_op(
        "integrate",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
        ],
        2,
        "cas.integrate(\"exp(-x^2)\", \"x\")",
        "Request an indefinite symbolic integral; unevaluated Integral output is an honest successful CAS result, not a proof.",
    ),
    cas_op(
        "solve",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
        ],
        2,
        "cas.solve(\"x^3 - 1\", \"x\")",
        "Solve one expression or equality for one named symbol and return the external producer's symbolic result.",
    ),
    cas_op(
        "apart",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
        ],
        2,
        "cas.apart(\"1 / (x * (x + 1))\", \"x\")",
        "Compute a partial-fraction decomposition in one variable.",
    ),
    cas_op(
        "collect",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
        ],
        2,
        "cas.collect(\"a*x + b*x + x^2\", \"x\")",
        "Collect coefficients by powers of one named symbol.",
    ),
    cas_op(
        "limit",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("point", ArgDomain::StrictText),
        ],
        3,
        "cas.limit(\"sin(x) / x\", \"x\", \"0\")",
        "Request a symbolic limit at one parsed point, including infinity constants admitted by the safe expression grammar.",
    ),
    cas_op(
        "substitute",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("replacement", ArgDomain::StrictText),
        ],
        3,
        "cas.substitute(\"x^2 + y\", \"x\", \"z + 1\")",
        "Substitute one named symbol with another safely parsed expression.",
    ),
    cas_op(
        "laplace_transform",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("target", ArgDomain::StrictText),
        ],
        3,
        "cas.laplace_transform(\"exp(-a*x)\", \"x\", \"s\")",
        "Request a symbolic Laplace transform and retain convergence-condition output from SymPy.",
    ),
    cas_op(
        "inverse_laplace_transform",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("target", ArgDomain::StrictText),
        ],
        3,
        "cas.inverse_laplace_transform(\"1 / (s + a)\", \"s\", \"x\")",
        "Request a symbolic inverse Laplace transform.",
    ),
    cas_op(
        "fourier_transform",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("target", ArgDomain::StrictText),
        ],
        3,
        "cas.fourier_transform(\"exp(-x^2)\", \"x\", \"k\")",
        "Request a symbolic Fourier transform using SymPy's convention.",
    ),
    cas_op(
        "inverse_fourier_transform",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("target", ArgDomain::StrictText),
        ],
        3,
        "cas.inverse_fourier_transform(\"exp(-k^2)\", \"k\", \"x\")",
        "Request a symbolic inverse Fourier transform using SymPy's convention.",
    ),
    cas_op(
        "series",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("point", ArgDomain::StrictText),
            ("order", ArgDomain::Int),
        ],
        4,
        "cas.series(\"exp(x)\", \"x\", \"0\", 12)",
        "Produce a symbolic series through a checked order in 1..64, retaining the order term.",
    ),
    cas_op(
        "summation",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("lower", ArgDomain::StrictText),
            ("upper", ArgDomain::StrictText),
        ],
        4,
        "cas.summation(\"k^2\", \"k\", \"1\", \"n\")",
        "Request a symbolic finite or infinite sum over one named index.",
    ),
    cas_op(
        "product",
        &[
            ("source", ArgDomain::StrictText),
            ("variable", ArgDomain::StrictText),
            ("lower", ArgDomain::StrictText),
            ("upper", ArgDomain::StrictText),
        ],
        4,
        "cas.product(\"k\", \"k\", \"1\", \"n\")",
        "Request a symbolic finite or infinite product over one named index.",
    ),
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
    equation_science("integer_nth_root", "number_theory", &[("value", ArgDomain::Int), ("degree", ArgDomain::Int)], ReturnKind::ExactInt, ShapeBehavior::ScalarOnly, "nonnegative exact value through 2^32-1 and integer degree in 1..=64", "integer_nth_root(28, 3)", "Floor exact integer root using bounded overflow-aware binary search."),
    equation_science("continued_fraction", "number_theory", &[("value", ArgDomain::Number)], ReturnKind::IntList, ShapeBehavior::Constructor, "one exact rational under the scalar bit ceiling", "continued_fraction(415 / 93)", "Canonical finite simple continued fraction using bounded Euclidean division."),
    equation_science("diophantine", "number_theory", &[("left", ArgDomain::Int), ("right", ArgDomain::Int), ("target", ArgDomain::Int)], ReturnKind::ExactIntPair, ShapeBehavior::Constructor, "three exact integers under the scalar bit ceiling with target divisible by gcd(left, right)", "diophantine(15, 21, 6)", "One deterministic exact solution to left*x + right*y = target from bounded extended Euclid."),
    equation_science("quadratic_residues", "number_theory", &[("modulus", ArgDomain::Int)], ReturnKind::IntList, ShapeBehavior::Constructor, "positive exact modulus at most 65,536", "quadratic_residues(11)", "Sorted distinct quadratic residues from a bounded exhaustive modular enumeration."),
    equation_science("discrete_log", "number_theory", &[("base", ArgDomain::Int), ("target", ArgDomain::Int), ("modulus", ArgDomain::Int)], ReturnKind::ExactInt, ShapeBehavior::ScalarOnly, "exact integer residues with modulus in 2..=65,536 and target in the generated orbit", "discrete_log(2, 8, 13)", "Least nonnegative modular exponent from a bounded exhaustive orbit search."),
    equation_science("primitive_root", "number_theory", &[("modulus", ArgDomain::Int)], ReturnKind::ExactInt, ShapeBehavior::ScalarOnly, "prime exact modulus in 2..=65,536", "primitive_root(17)", "Least primitive root of a bounded prime modulus, qualified against the prime factors of p-1."),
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
    equation_science("linear_interpolate", "interpolation", &[("xs", ArgDomain::NumericIterable), ("ys", ArgDomain::NumericIterable), ("x", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=64 equal finite samples with strictly increasing knots and a finite query inside the closed knot range", "linear_interpolate([0.0, 1.0], [2.0, 4.0], 0.25)", "Piecewise-linear interpolation without implicit extrapolation."),
    equation_science("nearest_interpolate", "interpolation", &[("xs", ArgDomain::NumericIterable), ("ys", ArgDomain::NumericIterable), ("x", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=64 equal finite samples with strictly increasing knots and a finite query inside the closed knot range", "nearest_interpolate([0.0, 1.0], [2.0, 4.0], 0.5)", "Nearest-neighbor interpolation; exact midpoint ties choose the lower knot."),
    equation_science("spline", "interpolation", &[("xs", ArgDomain::NumericIterable), ("ys", ArgDomain::NumericIterable), ("x", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "2..=64 equal finite samples with strictly increasing knots and a finite query inside the closed knot range", "spline([0.0, 1.0, 2.0], [0.0, 1.0, 0.0], 0.5)", "Natural cubic spline interpolation without implicit extrapolation."),
    equation_science("cubic_spline", "interpolation", &[("xs", ArgDomain::NumericIterable), ("ys", ArgDomain::NumericIterable), ("x", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "same bounded natural-cubic contract as spline", "cubic_spline([0.0, 1.0, 2.0], [0.0, 1.0, 0.0], 0.5)", "Explicit alias of the natural cubic spline evaluator."),
    equation_science("bspline", "interpolation", &[("control_points", ArgDomain::NumericIterable), ("degree", ArgDomain::Int), ("parameter", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=64 finite scalar control points, degree in 0..control_points.len(), and finite parameter in [0, 1]", "bspline([0.0, 1.0, 0.0], 2, 0.5)", "Open-uniform scalar B-spline evaluated by bounded de Boor recursion."),
    equation_science("resample", "interpolation", &[("values", ArgDomain::NumericIterable), ("count", ArgDomain::Int)], ReturnKind::Vector, ShapeBehavior::Constructor, "1..=1,000,000 finite real values and output count in the same range", "resample([0.0, 2.0], 5)", "Endpoint-preserving piecewise-linear resampling on a uniform index grid."),
    equation_science("rbf_interpolate", "interpolation", &[("points", ArgDomain::DenseRealMatrix), ("values", ArgDomain::NumericIterable), ("query", ArgDomain::NumericIterable), ("epsilon", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "1..=64 distinct finite points of matching dimension 1..=64, equal finite values, finite query, and epsilon > 0; Gaussian kernel system must pass checked dense solve", "rbf_interpolate([[0.0], [1.0]], [0.0, 1.0], [0.5], 1.0)", "Gaussian radial-basis interpolation with an explicit shape parameter and checked linear solve."),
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
    equation_science("probability", "statistics", &[("indicators", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "one nonempty finite 0/1 indicator sample of length at most 1,000,000", "probability([1, 0, 1])", "Empirical probability as the bounded mean of an explicit indicator sample."),
    equation_science("P", "statistics", &[("indicators", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "same explicit indicator-sample contract as probability", "P([1, 0, 1])", "Compact alias of empirical probability."),
    equation_science("conditional_probability", "statistics", &[("event", ArgDomain::NumericIterable), ("condition", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "equal nonempty finite 0/1 indicator samples of length at most 1,000,000 with at least one true condition", "conditional_probability([1, 0, 1], [1, 1, 0])", "Empirical P(event | condition) from paired explicit indicators."),
    equation_science("moment", "statistics", &[("values", ArgDomain::NumericIterable), ("order", ArgDomain::Int)], ReturnKind::Float, ShapeBehavior::Reduction, "one nonempty finite-real sample of length at most 1,000,000 and raw integer order in 0..=64; result must remain finite", "moment([1.0, 2.0, 3.0], 2)", "Raw empirical moment E[X^order] with compensated accumulation."),
    equation_science("quantile", "statistics", &[("values", ArgDomain::NumericIterable), ("probability", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Reduction, "one nonempty finite-real sample of length at most 1,000,000 and finite probability in [0, 1]", "quantile([1.0, 2.0, 4.0], 0.5)", "Deterministic linear empirical quantile after total-order sorting."),
    equation_science("histogram", "statistics", &[("values", ArgDomain::NumericIterable), ("bins", ArgDomain::Int)], ReturnKind::Any, ShapeBehavior::Reduction, "one nonempty finite-real sample of length at most 1,000,000 and 1..=65,536 equal-width bins", "histogram([0.0, 0.5, 1.0], 2)", "Pair of exact bin counts and finite edges over an automatic endpoint-inclusive range."),
    equation_science("mutual_information", "statistics", &[("joint", ArgDomain::DenseRealMatrix)], ReturnKind::Float, ShapeBehavior::Reduction, "one nonempty rank-2 nonnegative joint simplex summing to one within 1e-12", "mutual_information([[0.5, 0.0], [0.0, 0.5]])", "Discrete mutual information in nats from an explicit joint-probability matrix."),
    equation_science("MI", "statistics", &[("joint", ArgDomain::DenseRealMatrix)], ReturnKind::Float, ShapeBehavior::Reduction, "same explicit joint-simplex contract as mutual_information", "MI([[0.5, 0.0], [0.0, 0.5]])", "Compact alias of mutual_information."),
    equation_science("bayes_update", "statistics", &[("prior", ArgDomain::NumericIterable), ("likelihood", ArgDomain::NumericIterable)], ReturnKind::Vector, ShapeBehavior::Constructor, "equal nonempty finite vectors of length at most 1,000,000; prior is a simplex, likelihoods are nonnegative, and evidence is positive finite", "bayes_update([0.5, 0.5], [0.8, 0.2])", "Normalized categorical posterior from an explicit prior and likelihood vector."),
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
    equation_inference("regression", &[("xs", ArgDomain::NumericIterable), ("ys", ArgDomain::NumericIterable)], "same bounded simple ordinary least-squares contract as linear_regression", "regression([1.0, 2.0, 3.0], [2.0, 4.0, 5.0])", "Descriptive alias of linear_regression with the same six-field evidence vector."),
    equation_inference("pearson_test", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "equal finite vectors of length 3..=1,000,000 with positive variance on both sides", "pearson_test([1.0, 2.0, 3.0], [1.0, 2.0, 4.0])", "Pearson product-moment correlation and finite two-sided Student-t p-value."),
    equation_inference("spearman_test", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "equal finite vectors of length 3..=100,000 with nonconstant average-tie ranks", "spearman_test([1.0, 2.0, 2.0, 4.0], [4.0, 1.0, 2.0, 3.0])", "Spearman average-tie rank correlation with asymptotic two-sided p-value."),
    equation_inference("t_test_1samp", &[("samples", ArgDomain::NumericIterable), ("expected_mean", ArgDomain::Number)], "2..=1,000,000 finite samples with positive variance and a finite expected mean", "t_test_1samp([1.0, 2.0, 4.0], 2.0)", "One-sample Student t statistic, two-sided p-value, and degrees of freedom."),
    equation_inference("t_test_ind", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "two finite samples of length 2..=1,000,000 with positive combined Welch variance", "t_test_ind([1.0, 2.0, 3.0], [3.0, 4.0, 6.0])", "Welch independent-samples t statistic, two-sided p-value, and effective degrees of freedom."),
    equation_inference("t_test_rel", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "equal finite vectors of length 2..=1,000,000 with positive paired-difference variance", "t_test_rel([1.0, 2.0, 4.0], [1.5, 1.5, 2.0])", "Paired-samples t statistic, two-sided p-value, and degrees of freedom."),
    equation_inference("chi_square_test", &[("observed", ArgDomain::NumericIterable), ("expected", ArgDomain::NumericIterable)], "equal finite vectors of length 2..=1,000,000; observed >= 0, expected > 0, and totals equal within 64 eps", "chi_square_test([12.0, 18.0, 30.0], [15.0, 15.0, 30.0])", "Pearson chi-square goodness-of-fit statistic, survival probability, and degrees of freedom."),
    equation_inference("anova_oneway", &[("groups", ArgDomain::Any)], "a list or tuple of at least two nonempty finite-real groups, at most 1,000,000 total observations, positive within-group variance, and total observations > groups", "anova_oneway([[1.0, 2.0, 3.0], [3.0, 4.0, 6.0]])", "Classical one-way ANOVA F statistic, survival probability, numerator degrees of freedom, and denominator degrees of freedom."),
    equation_inference("mann_whitney_u", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], "two nonempty finite samples with at most 100,000 combined sortable observations and positive tie-corrected variance", "mann_whitney_u([1.0, 2.0, 3.0], [3.0, 4.0, 6.0])", "Mann-Whitney U for the first sample with tie correction, continuity correction, and asymptotic two-sided p-value."),
    equation_inference("ks_normal_test", &[("samples", ArgDomain::NumericIterable), ("loc", ArgDomain::Number), ("scale", ArgDomain::Number)], "1..=100,000 finite sortable observations, finite loc, and finite scale > 0", "ks_normal_test([-1.0, 0.0, 1.0], 0.0, 1.0)", "One-sample Kolmogorov-Smirnov statistic against a Normal CDF with bounded asymptotic two-sided p-value."),
    equation_science("choose", "arithmetic", &[("n", ArgDomain::Int), ("k", ArgDomain::Int)], ReturnKind::ExactInt, ShapeBehavior::ScalarOnly, "exact machine integers with n >= 0 and 0 <= k <= n", "choose(8, 3)", "Exact binomial coefficient; descriptive alias of C(n, k)."),
    equation_science("beta", "special", &[("left", ArgDomain::Number), ("right", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "two positive finite real scalars with a finite log-gamma result", "beta(2.0, 3.0)", "Finite-real beta function evaluated through a stable log-gamma quotient."),
    equation_science("bessel_j", "special", &[("order", ArgDomain::Int), ("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "integer order fitting i32 and a finite real scalar whose result remains finite", "bessel_j(0, 1.0)", "Integer-order Bessel function of the first kind through the pinned libm kernel."),
    equation_science("bessel_y", "special", &[("order", ArgDomain::Int), ("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "integer order fitting i32 and a positive finite real scalar whose result remains finite", "bessel_y(0, 1.0)", "Integer-order Bessel function of the second kind through the pinned libm kernel."),
    equation_science("zeta", "special", &[("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite real s > 0 except the pole at s = 1", "zeta(2.0)", "Bounded finite-real Riemann zeta using a fixed Euler-Maclaurin evaluation."),
    equation_science("polylog", "special", &[("order", ArgDomain::Number), ("argument", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "finite real order and argument |z| < 1, converging within 100,000 compensated series terms", "polylog(2.0, 0.5)", "Bounded finite-real polylogarithm from its defining convergent series."),
    equation_science("legendre", "special", &[("order", ArgDomain::Int), ("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "integer order 0..=10,000 and finite real scalar with finite recurrence intermediates", "legendre(3, 0.5)", "Legendre polynomial evaluated by its checked three-term recurrence."),
    equation_science("hermite", "special", &[("order", ArgDomain::Int), ("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "integer order 0..=10,000 and finite real scalar with finite recurrence intermediates", "hermite(3, 0.5)", "Physicists' Hermite polynomial evaluated by its checked three-term recurrence."),
    equation_science("lgamma", "special", &[("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "one finite real scalar whose log-gamma result remains finite", "lgamma(5.0)", "Natural logarithm of absolute gamma through the pinned finite libm kernel."),
    equation_science("erf", "special", &[("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "one finite real scalar", "erf(0.5)", "Error function through the pinned finite libm kernel."),
    equation_science("erfc", "special", &[("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "one finite real scalar", "erfc(0.5)", "Complementary error function through the pinned finite libm kernel."),
    equation_science("Γ", "special", &[("value", ArgDomain::NumberOrTensor)], ReturnKind::MatchInput, ShapeBehavior::Elementwise, "same bounded finite scalar/tensor domain as gamma", "Γ(4.0)", "Unicode alias of the checked gamma function."),
    equation_science("Β", "special", &[("left", ArgDomain::Number), ("right", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "same positive finite-real domain as beta", "Β(2.0, 3.0)", "Unicode alias of the checked beta function."),
    equation_science("Jν", "special", &[("order", ArgDomain::Int), ("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "same bounded integer-order finite-real domain as bessel_j", "Jν(0, 1.0)", "Unicode alias of the checked integer-order Bessel J function."),
    equation_science("Yν", "special", &[("order", ArgDomain::Int), ("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "same bounded integer-order positive-real domain as bessel_y", "Yν(0, 1.0)", "Unicode alias of the checked integer-order Bessel Y function."),
    equation_science("ζ", "special", &[("value", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::ScalarOnly, "same finite-real domain as zeta", "ζ(2.0)", "Unicode alias of the bounded Riemann zeta function."),
    equation_science("conjugate", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "finite real/complex/symbolic scalar or rank-1/rank-2 dense real/complex value", "conjugate(imaginary_unit)", "Complex conjugation, preserving real values and dense shape."),
    equation_science("conj", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "same finite scalar and dense-container contract as conjugate", "conj(imaginary_unit)", "Compact alias of conjugate."),
    equation_science("overbar", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "same finite scalar and dense-container contract as conjugate", "overbar(imaginary_unit)", "Textual alias of complex conjugation."),
    equation_science("real_part", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "finite real/complex/symbolic scalar or rank-1/rank-2 dense real/complex value", "real_part(imaginary_unit)", "Real-part projection preserving dense shape."),
    equation_science("Re", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "same finite scalar and dense-container contract as real_part", "Re(imaginary_unit)", "Conventional alias of real_part."),
    equation_science("imag_part", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "finite real/complex/symbolic scalar or rank-1/rank-2 dense real/complex value", "imag_part(imaginary_unit)", "Imaginary-part projection preserving dense shape; real inputs yield exact or shaped zero."),
    equation_science("Im", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "same finite scalar and dense-container contract as imag_part", "Im(imaginary_unit)", "Conventional alias of imag_part."),
    equation_science("polar", "elementary", &[("value", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::ScalarOnly, "one finite real or complex scalar; radius must remain finite", "polar(imaginary_unit)", "Principal polar pair (radius, angle) with angle in [-pi, pi]."),
    equation_science("mod", "arithmetic", &[("left", ArgDomain::Any), ("right", ArgDomain::Any)], ReturnKind::Any, ShapeBehavior::Elementwise, "two compatible exact, finite-real, symbolic, vector, or matrix numeric operands under ordinary equation broadcasting rules; divisor must be nonzero", "mod(17, 5)", "Python-compatible modulo as a callable alias of the % operator."),
    equation_science("greater", "sets_logic", &[("left", ArgDomain::Number), ("right", ArgDomain::Number)], ReturnKind::Bool, ShapeBehavior::ScalarOnly, "two ordered finite real or exact rational scalars", "greater(3, 2)", "Strict numeric greater-than predicate with exact comparison before any float boundary."),
    equation_science("supremum", "sets_logic", &[("values", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "one nonempty flat iterable of at most 1,000,000 finite real values", "supremum([1.0, 4.0, 2.0])", "Maximum of an explicit bounded finite numeric iterable."),
    equation_science("sup", "sets_logic", &[("values", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "same bounded finite-iterable contract as supremum", "sup([1.0, 4.0, 2.0])", "Compact alias of supremum."),
    equation_science("infimum", "sets_logic", &[("values", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "one nonempty flat iterable of at most 1,000,000 finite real values", "infimum([1.0, 4.0, 2.0])", "Minimum of an explicit bounded finite numeric iterable."),
    equation_science("inf", "sets_logic", &[("values", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Reduction, "same bounded finite-iterable contract as infimum", "inf([1.0, 4.0, 2.0])", "Compact alias of infimum."),
    equation_science("distance", "geometry", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Geometry, "matching nonempty finite-real vectors of dimension 1..=64", "distance([0.0, 0.0], [3.0, 4.0])", "Euclidean distance with checked shape, dimension, and finite-result bounds."),
    equation_science("d", "geometry", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Geometry, "same bounded Euclidean-vector contract as distance", "d([0.0, 0.0], [3.0, 4.0])", "Compact alias of distance."),
    equation_science("angle", "geometry", &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)], ReturnKind::Float, ShapeBehavior::Geometry, "matching nonzero finite-real vectors of dimension 1..=64", "angle([1.0, 0.0], [0.0, 1.0])", "Principal Euclidean vector angle in [0, pi], with clamped roundoff and typed zero-vector failure."),
    equation_science("geodesic", "manifolds", &[("start", ArgDomain::NumericIterable), ("target", ArgDomain::NumericIterable), ("radius", ArgDomain::Number), ("segments", ArgDomain::Int)], ReturnKind::Matrix, ShapeBehavior::Geometry, "non-antipodal matching points on a finite positive-radius round sphere, dimension 1..=64, and segments in 1..=4095", "geodesic([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0, 4)", "Sampled shortest round-sphere geodesic through logarithmic and exponential maps, including both endpoints."),
    equation_science("coordinate_transform", "geometry", &[("matrix", ArgDomain::DenseRealMatrix), ("point", ArgDomain::NumericIterable), ("offset", ArgDomain::NumericIterable)], ReturnKind::Vector, ShapeBehavior::Geometry, "finite dense-real matrix with 1..=64 rows, columns equal to point dimension, and offset length equal to rows", "coordinate_transform([[0.0, -1.0], [1.0, 0.0]], [2.0, 3.0], [1.0, -1.0])", "Explicit affine coordinate transform matrix * point + offset."),
    equation_science("field.gradient", "geometry", &[("field", ArgDomain::Callable), ("point", ArgDomain::NumericIterable), ("step", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Geometry, "one-argument scalar field, finite point of dimension 1..=64, finite step > 0, and at most 1,024 central-difference evaluations", "field.gradient(scalar_field, [1.0, 2.0, 3.0], 0.0001)", "Bounded central-difference gradient of a scalar field."),
    equation_science("divergence", "geometry", &[("field", ArgDomain::Callable), ("point", ArgDomain::NumericIterable), ("step", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Geometry, "one-argument vector field returning the point dimension, finite point dimension 1..=64, finite step > 0, and at most 1,024 evaluations", "divergence(vector_field, [1.0, 2.0, 3.0], 0.0001)", "Bounded central-difference divergence of a vector field."),
    equation_science("div", "geometry", &[("field", ArgDomain::Callable), ("point", ArgDomain::NumericIterable), ("step", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Geometry, "same bounded vector-field contract as divergence", "div(vector_field, [1.0, 2.0, 3.0], 0.0001)", "Compact alias of divergence."),
    equation_science("curl", "geometry", &[("field", ArgDomain::Callable), ("point", ArgDomain::NumericIterable), ("step", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Geometry, "one-argument three-dimensional finite vector field and finite step > 0 under six evaluations", "curl(vector_field, [1.0, 2.0, 3.0], 0.0001)", "Bounded central-difference curl in three dimensions."),
    equation_science("laplacian", "geometry", &[("field", ArgDomain::Callable), ("point", ArgDomain::NumericIterable), ("step", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Geometry, "one-argument scalar field, finite point dimension 1..=64, finite step > 0, and at most 1,024 evaluations", "laplacian(scalar_field, [1.0, 2.0, 3.0], 0.0001)", "Bounded central-difference scalar Laplacian."),
    equation_science("convex_hull", "geometry", &[("points", ArgDomain::DenseRealMatrix)], ReturnKind::Matrix, ShapeBehavior::Geometry, "1..=4,096 finite two-dimensional points", "convex_hull([[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.5, 0.5]])", "Deterministic monotone-chain planar convex hull without a repeated closing point."),
    equation_science("conv", "geometry", &[("points", ArgDomain::DenseRealMatrix)], ReturnKind::Matrix, ShapeBehavior::Geometry, "same bounded planar point contract as convex_hull", "conv([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]])", "Compact alias of convex_hull."),
    equation_science("affine_hull", "geometry", &[("points", ArgDomain::DenseRealMatrix)], ReturnKind::Matrix, ShapeBehavior::Geometry, "1..=4,096 matching finite-real points of dimension 1..=64", "affine_hull([[1.0, 2.0], [2.0, 2.0], [1.0, 4.0]])", "Affine-hull origin followed by a deterministic orthonormal basis from modified Gram-Schmidt."),
    equation_science("aff", "geometry", &[("points", ArgDomain::DenseRealMatrix)], ReturnKind::Matrix, ShapeBehavior::Geometry, "same bounded finite point contract as affine_hull", "aff([[1.0, 2.0], [2.0, 2.0], [1.0, 4.0]])", "Compact alias of affine_hull."),
    equation_science("volume", "geometry", &[("vertices", ArgDomain::DenseRealMatrix)], ReturnKind::Float, ShapeBehavior::Geometry, "exactly dimension + 1 finite-real simplex vertices in dimension 1..=16", "volume([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]])", "Absolute simplex determinant divided by dimension factorial."),
    equation_science("vol", "geometry", &[("vertices", ArgDomain::DenseRealMatrix)], ReturnKind::Float, ShapeBehavior::Geometry, "same bounded simplex contract as volume", "vol([[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]])", "Compact alias of volume."),
    equation_science("sphere.project", "manifolds", &[("point", ArgDomain::NumericIterable), ("radius", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Geometry, "nonzero finite-real point of dimension 1..=64 and finite radius > 0", "sphere.project([2.0, 0.0, 0.0], 1.0)", "Radial projection onto a round sphere."),
    equation_science("sphere.tangent", "manifolds", &[("point", ArgDomain::NumericIterable), ("vector", ArgDomain::NumericIterable), ("radius", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Geometry, "matching finite vectors of dimension 1..=64, point on the positive-radius sphere", "sphere.tangent([1.0, 0.0, 0.0], [1.0, 1.0, 0.0], 1.0)", "Orthogonal projection of an ambient vector into a round-sphere tangent space."),
    equation_science("sphere.exp", "manifolds", &[("point", ArgDomain::NumericIterable), ("tangent", ArgDomain::NumericIterable), ("radius", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Geometry, "point on a finite positive-radius sphere and matching finite ambient tangent vector, dimension 1..=64", "sphere.exp([1.0, 0.0, 0.0], [0.0, 1.5707963267948966, 0.0], 1.0)", "Closed-form round-sphere exponential map after checked tangent projection."),
    equation_science("sphere.log", "manifolds", &[("point", ArgDomain::NumericIterable), ("target", ArgDomain::NumericIterable), ("radius", ArgDomain::Number)], ReturnKind::Vector, ShapeBehavior::Geometry, "matching non-antipodal points on a finite positive-radius sphere, dimension 1..=64", "sphere.log([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0)", "Principal round-sphere logarithmic map; antipodal ambiguity fails typed."),
    equation_science("sphere.distance", "manifolds", &[("point", ArgDomain::NumericIterable), ("target", ArgDomain::NumericIterable), ("radius", ArgDomain::Number)], ReturnKind::Float, ShapeBehavior::Geometry, "matching points on a finite positive-radius sphere, dimension 1..=64", "sphere.distance([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], 1.0)", "Principal round-sphere geodesic distance."),
    equation_science("betti_numbers", "topology", &[("facets", ArgDomain::List)], ReturnKind::IntList, ShapeBehavior::Topology, "1..=4,096 maximal nonempty simplices with nonnegative exact vertices, at most 13 vertices per facet, 4,096 distinct vertices, 32,768 closure simplices, 4,000,000 boundary words, and 100,000,000 elimination XORs", "betti_numbers([[0, 1], [1, 2], [0, 2]])", "Exact F2 Betti numbers of the complete downward closure of finite maximal simplices."),
    equation_science("euler_characteristic", "topology", &[("facets", ArgDomain::List)], ReturnKind::ExactInt, ShapeBehavior::Topology, "same bounded finite simplicial-complex contract as betti_numbers", "euler_characteristic([[0, 1, 2]])", "Exact alternating simplex-count Euler characteristic."),
    equation_science("simplicial_topology", "topology", &[("facets", ArgDomain::List)], ReturnKind::TopologySummary, ShapeBehavior::Topology, "same bounded finite simplicial-complex contract as betti_numbers", "simplicial_topology([[0, 1, 2]])", "Exact tuple of Betti numbers, simplex counts by dimension, and Euler characteristic."),
    equation_science("finite_difference", "discrete", &[("values", ArgDomain::ExactIntIterable), ("order", ArgDomain::Int)], ReturnKind::IntList, ShapeBehavior::Discrete, "1..=4,096 exact integers, order nonnegative and smaller than the input length, exact intermediates at most 16,384 bits", "finite_difference([1, 4, 9, 16], 2)", "Exact forward finite differences at the requested order."),
    equation_science("recurrence", "discrete", &[("initial", ArgDomain::ExactIntIterable), ("coefficients", ArgDomain::ExactIntIterable), ("count", ArgDomain::Int)], ReturnKind::IntList, ShapeBehavior::Discrete, "matching initial/coefficient lengths in 1..=64, count from the order through 100,000, exact values at most 16,384 bits, and at most 100,000,000 multiply-adds", "recurrence([0, 1], [1, 1], 8)", "Exact constant-coefficient recurrence where coefficient j multiplies the j-th preceding term."),
    equation_science("combinations", "discrete", &[("values", ArgDomain::ExactIntIterable), ("choose", ArgDomain::Int)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "1..=128 exact integers, choose in 0..=length, and at most 100,000 position-distinct outputs", "combinations([1, 2, 3], 2)", "Lexicographically indexed combinations preserving input order and position multiplicity."),
    equation_science("permutations", "discrete", &[("values", ArgDomain::ExactIntIterable), ("length", ArgDomain::Int)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "1..=128 exact integers, length in 0..=input length, and at most 100,000 position-distinct outputs", "permutations([1, 2, 3], 2)", "Deterministic partial permutations preserving input position identity."),
    equation_science("integer_partitions", "discrete", &[("value", ArgDomain::Int)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "positive exact integer at most 128 and at most 100,000 outputs", "integer_partitions(5)", "Exact integer partitions in descending lexicographic part order."),
    equation_science("stirling_numbers", "discrete", &[("n", ArgDomain::Int), ("k", ArgDomain::Int), ("kind", ArgDomain::Int)], ReturnKind::ExactInt, ShapeBehavior::Discrete, "0 <= k <= n <= 256, kind exactly 1 or 2, and exact intermediates at most 16,384 bits", "stirling_numbers(5, 2, 2)", "Unsigned Stirling number of the first kind or set-partition Stirling number of the second kind."),
    equation_science("mobius_inversion", "discrete", &[("values", ArgDomain::ExactIntIterable)], ReturnKind::IntList, ShapeBehavior::Discrete, "1..=4,096 exact values g(1)..g(n), interpreted as g(n)=sum over divisors d of f(d), with 16,384-bit results", "mobius_inversion([1, 3, 4, 7])", "Exact divisor-poset Möbius inversion returning f(1)..f(n)."),
    equation_science("shortest_path", "discrete", &[("adjacency", ArgDomain::DenseRealMatrix), ("source", ArgDomain::Int), ("target", ArgDomain::Int)], ReturnKind::GraphPath, ShapeBehavior::Discrete, "finite nonnegative square weighted adjacency of size 1..=512, zero meaning no edge, in-range vertices, reachable target, and finite path sums", "shortest_path([[0.0, 2.0, 5.0], [0.0, 0.0, 1.0], [0.0, 0.0, 0.0]], 0, 2)", "Deterministic Dijkstra distance and vertex path for a directed nonnegative graph."),
    equation_science("connected_components", "discrete", &[("adjacency", ArgDomain::DenseRealMatrix)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "finite nonnegative square adjacency of size 1..=512; directed edges are interpreted by weak connectivity", "connected_components([[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 0.0]])", "Canonical ascending weakly connected components."),
    equation_science("max_flow", "discrete", &[("capacity", ArgDomain::DenseRealMatrix), ("source", ArgDomain::Int), ("sink", ArgDomain::Int)], ReturnKind::Float, ShapeBehavior::Discrete, "finite nonnegative square capacities of size 1..=128, distinct in-range source/sink, at most 100,000,000 residual-edge visits, and finite totals", "max_flow([[0.0, 3.0, 2.0, 0.0], [0.0, 0.0, 1.0, 2.0], [0.0, 0.0, 0.0, 3.0], [0.0, 0.0, 0.0, 0.0]], 0, 3)", "Deterministic Edmonds-Karp maximum-flow value with bounded residual work."),
    equation_science("matching", "discrete", &[("adjacency", ArgDomain::DenseRealMatrix)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "finite nonnegative rectangular bipartite adjacency with each side in 1..=512", "matching([[1.0, 1.0, 0.0], [0.0, 1.0, 1.0]])", "Deterministic maximum-cardinality bipartite matching as sorted [left, right] pairs."),
    equation_science("coloring", "discrete", &[("adjacency", ArgDomain::DenseRealMatrix)], ReturnKind::IntList, ShapeBehavior::Discrete, "finite nonnegative symmetric loop-free adjacency of size 1..=512", "coloring([[0.0, 1.0, 1.0], [1.0, 0.0, 1.0], [1.0, 1.0, 0.0]])", "Deterministic vertex-order greedy proper coloring; color ids are zero-based and no minimum-color claim is made."),
    equation_science("graph_laplacian", "discrete", &[("adjacency", ArgDomain::DenseRealMatrix)], ReturnKind::Matrix, ShapeBehavior::Discrete, "finite nonnegative symmetric loop-free weighted adjacency of size 1..=512 with finite degree sums", "graph_laplacian([[0.0, 2.0], [2.0, 0.0]])", "Unnormalized weighted graph Laplacian D - A."),
    equation_science("orbit", "discrete", &[("update", ArgDomain::Callable), ("initial", ArgDomain::NumericIterable), ("steps", ArgDomain::Int)], ReturnKind::Matrix, ShapeBehavior::Discrete, "one-argument state update preserving a finite dense-real dimension in 1..=64, steps in 0..=100,000, and bounded output storage", "orbit(discrete_update, [0.0], 3)", "Explicit discrete-time orbit including the initial state and every callback-produced iterate."),
    equation_science("csp", "constraints", &[("domains", ArgDomain::List), ("relations", ArgDomain::List), ("max_solutions", ArgDomain::Int)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "1..=12 explicit finite exact-integer domains; pure [variable_indices, allowed_tuples] table relations; at most 1,000,000 assignments, 20,000,000 relation cells, and an exact 1..=4,096 model output ceiling", "csp([[0, 1, 2], [0, 1, 2]], [[[0, 1], [[0, 2], [1, 1], [2, 0]]]], 8)", "Exhaustively solve a bounded pure finite table-CSP in canonical lexicographic order; output ceilings fail typed rather than returning a model prefix."),
    equation_science("solve_constraints", "constraints", &[("domains", ArgDomain::List), ("relations", ArgDomain::List), ("max_solutions", ArgDomain::Int)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "same exact bounded finite table-CSP contract as csp", "solve_constraints([[0, 1]], [[[0], [[1]]]], 4)", "Enumerate the complete bounded finite model set without invoking user callbacks or effects."),
    equation_science("sat", "constraints", &[("domains", ArgDomain::List), ("relations", ArgDomain::List)], ReturnKind::Bool, ShapeBehavior::Discrete, "same exact bounded finite table-CSP contract as csp; decision may stop at the first canonical model", "sat([[0, 1]], [[[0], [[1]]]])", "Decide satisfiability for a bounded finite table-CSP; false is backed by exhaustive enumeration of the accepted search space."),
    equation_science("category_validate", "category_type", &[("category", ArgDomain::List)], ReturnKind::Bool, ShapeBehavior::Discrete, "finite category encoded as [object_count, sources, targets, identities, composition], with 1..=64 objects, 1..=128 morphisms, exact in-range indices, -1 only for non-composable pairs, and bounded exhaustive law checks", "category_validate([2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]])", "Validate endpoint closure, composition totality on composable pairs, identities, and associativity for a finite category."),
    equation_science("category_compose", "category_type", &[("category", ArgDomain::List), ("after", ArgDomain::Int), ("before", ArgDomain::Int)], ReturnKind::ExactInt, ShapeBehavior::Discrete, "valid bounded finite category and two in-range composable morphism indices; composition orientation is after o before", "category_compose([2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]], 1, 2)", "Compose two morphisms only after replaying the complete finite-category laws."),
    equation_science("category_hom", "category_type", &[("category", ArgDomain::List), ("source", ArgDomain::Int), ("target", ArgDomain::Int)], ReturnKind::IntList, ShapeBehavior::Discrete, "valid bounded finite category and two in-range object indices", "category_hom([2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]], 0, 1)", "Return canonical ascending morphism indices in the requested finite hom-set."),
    equation_science("category_isomorphisms", "category_type", &[("category", ArgDomain::List)], ReturnKind::NestedIntList, ShapeBehavior::Discrete, "valid bounded finite category", "category_isomorphisms([2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]])", "Return canonical [morphism, inverse] pairs whose two compositions are the corresponding identities."),
    equation_science("functor_validate", "category_type", &[("source", ArgDomain::List), ("target", ArgDomain::List), ("object_map", ArgDomain::ExactIntIterable), ("morphism_map", ArgDomain::ExactIntIterable)], ReturnKind::Bool, ShapeBehavior::Discrete, "two valid bounded finite categories and complete in-range object/morphism maps", "functor_validate([2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]], [2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]], [0, 1], [0, 1, 2])", "Check endpoint, identity, and composition preservation for a total finite functor map."),
    equation_science("natural_transformation_validate", "category_type", &[("source", ArgDomain::List), ("target", ArgDomain::List), ("left_objects", ArgDomain::ExactIntIterable), ("left_morphisms", ArgDomain::ExactIntIterable), ("right_objects", ArgDomain::ExactIntIterable), ("right_morphisms", ArgDomain::ExactIntIterable), ("components", ArgDomain::ExactIntIterable)], ReturnKind::Bool, ShapeBehavior::Discrete, "two valid bounded finite categories, two valid functor maps, and one in-range component morphism per source object", "natural_transformation_validate([2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]], [2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]], [0, 1], [0, 1, 2], [0, 1], [0, 1, 2], [0, 1])", "Check component endpoints and every naturality square for two bounded finite functors."),
    equation_science("stlc_type", "category_type", &[("term", ArgDomain::List), ("context", ArgDomain::List)], ReturnKind::Any, ShapeBehavior::Symbolic, "tagged simply typed lambda-calculus term with de Bruijn indices, Unit/Bool/Nat/function/product/sum types, at most 256 context entries, depth 128, 4,096 combined term/annotation nodes, and 4,096 context type nodes", "stlc_type([\"lam\", \"Nat\", [\"var\", 0]], [])", "Infer the exact type of a bounded STLC term; unbound variables and ill-typed eliminations fail typed."),
    equation_science("stlc_check", "category_type", &[("term", ArgDomain::List), ("context", ArgDomain::List), ("expected", ArgDomain::Any)], ReturnKind::Bool, ShapeBehavior::Symbolic, "same bounded STLC term/context contract as stlc_type and one well-formed expected type", "stlc_check([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], [], \"Nat\")", "Compare bounded STLC inference with an explicit well-formed expected type."),
    equation_science("stlc_normalize", "category_type", &[("term", ArgDomain::List), ("max_steps", ArgDomain::Int)], ReturnKind::Any, ShapeBehavior::Symbolic, "closed well-typed bounded STLC term, reduction budget 0..=10,000, and normalized output at most 100,000 combined term/annotation nodes", "stlc_normalize([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], 1)", "Compute capture-avoiding leftmost-outermost beta/product/sum/boolean/Nat normal form or fail on budget exhaustion."),
    equation_science("stlc_definitional_equal", "category_type", &[("left", ArgDomain::List), ("right", ArgDomain::List), ("max_steps", ArgDomain::Int)], ReturnKind::Bool, ShapeBehavior::Symbolic, "two closed well-typed bounded STLC terms and a per-term reduction budget 0..=10,000", "stlc_definitional_equal([\"app\", [\"lam\", \"Nat\", [\"var\", 0]], [\"nat\", 7]], [\"nat\", 7], 1)", "Decide bounded STLC definitional equality only between terms of the same inferred type by exact capture-avoiding normalization."),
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
        domain: "finite dense real state; `rk45` supports dimension 1..=256, while `backward_euler` supports 1..=32 with bounded finite-difference Newton work; finite rtol > 0, atol >= 0, max_steps in 1..=1,000,000, finite real parameter vector of length 0..=64, and a final supported literal solver id",
        returns: ReturnKind::OdeSolution,
        shape: ShapeBehavior::TimeEvolution,
        effects: &[],
        example: "ode(ode_rhs, 0.0, [1.0], 1.0, 1e-9, 1e-12, 10000, [], \"rk45\")",
        doc: "Bounded ODE solver selected by its final method argument: `rk45` is adaptive Dormand-Prince 5(4), while `backward_euler` is an implicit first-order stiff method with adaptive step doubling and bounded finite-difference Newton solves. Both return (Approx(final_state), accepted_steps, rejected_steps); parameter-vector items follow (t, y). Unsupported methods, events, dense output, and sensitivities fail typed.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "dae",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "dae",
        arity: Arity { min: 10, max: Some(10) },
        params: &[
            ("residual", ArgDomain::Callable),
            ("t0", ArgDomain::Number),
            ("y0", ArgDomain::NumericIterable),
            ("ydot0", ArgDomain::NumericIterable),
            ("t1", ArgDomain::Number),
            ("rtol", ArgDomain::Number),
            ("atol", ArgDomain::Number),
            ("max_steps", ArgDomain::Int),
            ("params", ArgDomain::NumericIterable),
            ("method", ArgDomain::StrictText),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "consistent residual-form index-1 finite dense-real DAE F(t, y, ydot)=0 of dimension 1..=32; bounded finite-difference Newton work, finite tolerances, 1..=1,000,000 steps, 0..=64 parameters, and final literal method `backward_euler`",
        returns: ReturnKind::OdeSolution,
        shape: ShapeBehavior::TimeEvolution,
        effects: &[],
        example: "dae(dae_residual_system, 0.0, [1.0, 1.0], [-1.0, -2.0], 0.1, 1e-5, 1e-8, 10000, [], \"backward_euler\")",
        doc: "Bounded residual-form index-1 DAE integration by implicit Euler with adaptive step doubling. Initial residual consistency, every nonlinear solve, state shape, finiteness, callback evaluations, and step work fail typed; returns (Approx(final_state), accepted_steps, rejected_steps).",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "poisson",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "pde",
        arity: Arity { min: 5, max: Some(5) },
        params: &[
            ("source", ArgDomain::NumericIterable),
            ("x0", ArgDomain::Number),
            ("x1", ArgDomain::Number),
            ("left", ArgDomain::Number),
            ("right", ArgDomain::Number),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "one-dimensional uniform grid, 1..=4,094 finite interior source samples, finite x1 > x0, and fixed finite Dirichlet boundaries",
        returns: ReturnKind::ApproxVector,
        shape: ShapeBehavior::TimeEvolution,
        effects: &[],
        example: "poisson([2.0, 2.0, 2.0], 0.0, 1.0, 0.0, 0.0)",
        doc: "Solve -u''=source on a bounded uniform one-dimensional grid by a centered second-order Dirichlet tridiagonal solve; returns an Approx vector including both boundaries and a normalized discrete residual.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "heat_equation",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "pde",
        arity: Arity { min: 7, max: Some(7) },
        params: &[
            ("initial", ArgDomain::NumericIterable),
            ("diffusivity", ArgDomain::Number),
            ("dx", ArgDomain::Number),
            ("dt", ArgDomain::Number),
            ("steps", ArgDomain::Int),
            ("left", ArgDomain::Number),
            ("right", ArgDomain::Number),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "one-dimensional uniform grid of 3..=4,096 finite points with matching fixed Dirichlet endpoints, finite diffusivity > 0, dx > 0, dt >= 0, and at most 32,000,000 bounded point-steps",
        returns: ReturnKind::ApproxVector,
        shape: ShapeBehavior::TimeEvolution,
        effects: &[],
        example: "heat_equation([0.0, 1.0, 0.0], 0.1, 0.5, 0.01, 2, 0.0, 0.0)",
        doc: "Evolve the one-dimensional heat equation by unconditionally stable Crank-Nicolson tridiagonal steps; returns an Approx final grid with the final normalized discrete residual.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "wave_equation",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "pde",
        arity: Arity { min: 8, max: Some(8) },
        params: &[
            ("initial", ArgDomain::NumericIterable),
            ("velocity", ArgDomain::NumericIterable),
            ("wave_speed", ArgDomain::Number),
            ("dx", ArgDomain::Number),
            ("dt", ArgDomain::Number),
            ("steps", ArgDomain::Int),
            ("left", ArgDomain::Number),
            ("right", ArgDomain::Number),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "one-dimensional uniform grid of 3..=4,096 finite points and matching finite velocity, fixed Dirichlet endpoints with zero endpoint velocity, finite wave_speed > 0, dx > 0, dt >= 0, CFL <= 1, and at most 32,000,000 bounded point-steps",
        returns: ReturnKind::ApproxVector,
        shape: ShapeBehavior::TimeEvolution,
        effects: &[],
        example: "wave_equation([0.0, 1.0, 0.0], [0.0, 0.0, 0.0], 1.0, 0.5, 0.01, 2, 0.0, 0.0)",
        doc: "Evolve the one-dimensional wave equation by a centered CFL-checked leapfrog scheme; returns an Approx final grid with a normalized discrete recurrence residual.",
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
    NativeSignature {
        module: NativeModule::Equation,
        name: "quadratic_program",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 4, max: Some(5) },
        params: &[
            ("quadratic", ArgDomain::Any),
            ("linear", ArgDomain::NumericIterable),
            ("coefficients", ArgDomain::Any),
            ("rhs", ArgDomain::NumericIterable),
            ("max_active_sets", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "minimize 0.5 x'Qx + c'x subject to A x <= b and x >= 0; finite symmetric positive-definite Q, 1..=8 variables/constraints, and at most 100,000 exhaustively preflighted active sets",
        returns: ReturnKind::OptimizationProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "quadratic_program([[2.0, 0.0], [0.0, 2.0]], [-2.0, -4.0], [[1.0, 1.0], [1.0, 0.0], [0.0, 1.0]], [2.5, 2.0, 2.0])",
        doc: "Strictly-convex dense-real QP solved by bounded exhaustive active-set KKT enumeration; returns a global-convex optimum with replayable primal/stationarity residual, or an explicit non-optimal status.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "qp",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 4, max: Some(5) },
        params: &[
            ("quadratic", ArgDomain::Any),
            ("linear", ArgDomain::NumericIterable),
            ("coefficients", ArgDomain::Any),
            ("rhs", ArgDomain::NumericIterable),
            ("max_active_sets", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "alias of quadratic_program over the same bounded strictly-convex dense-real standard form",
        returns: ReturnKind::OptimizationProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "qp([[2.0]], [-4.0], [[1.0]], [3.0])",
        doc: "Alias of quadratic_program with identical convexity, KKT enumeration, status, residual, bound, and scope semantics.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "nonlinear_program",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 7, max: Some(7) },
        params: &[
            ("objective", ArgDomain::Callable),
            ("initial", ArgDomain::NumericIterable),
            ("lower", ArgDomain::NumericIterable),
            ("upper", ArgDomain::NumericIterable),
            ("max_iterations", ArgDomain::Int),
            ("tolerance", ArgDomain::Number),
            ("method", ArgDomain::StrictText),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "finite scalar callback over a 1..=32-dimensional finite box, bounded finite-difference/line-search work, max_iterations in 1..=10,000, tolerance in 1e-12..=1e-2, and final literal method `projected_gradient_fd`",
        returns: ReturnKind::OptimizationProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "nonlinear_program(optimization_objective, [0.0, 0.0], [-2.0, -2.0], [2.0, 2.0], 1000, 1e-7, \"projected_gradient_fd\")",
        doc: "Deterministic box-projected finite-difference gradient descent with Armijo search; a converged result is explicitly local-first-order, while exhausted or stalled work is never labeled optimal.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "nlp",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 7, max: Some(7) },
        params: &[
            ("objective", ArgDomain::Callable),
            ("initial", ArgDomain::NumericIterable),
            ("lower", ArgDomain::NumericIterable),
            ("upper", ArgDomain::NumericIterable),
            ("max_iterations", ArgDomain::Int),
            ("tolerance", ArgDomain::Number),
            ("method", ArgDomain::StrictText),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "alias of nonlinear_program over the same bounded finite box and local-first-order method contract",
        returns: ReturnKind::OptimizationProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "nlp(optimization_objective, [0.0, 0.0], [-2.0, -2.0], [2.0, 2.0], 1000, 1e-7, \"projected_gradient_fd\")",
        doc: "Alias of nonlinear_program; preserves the explicit method, local scope, projected-gradient residual, and typed exhaustion contract.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "mixed_integer_program",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 4, max: Some(5) },
        params: &[
            ("objective", ArgDomain::NumericIterable),
            ("coefficients", ArgDomain::Any),
            ("rhs", ArgDomain::NumericIterable),
            ("integer_indices", ArgDomain::ExactIntIterable),
            ("max_nodes", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "maximize c'x subject to A x <= b and x >= 0 with 1..=32 sorted unique integer-variable indices; finite dense LP limits and 1..=10,000 deterministic branch nodes",
        returns: ReturnKind::OptimizationProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "mixed_integer_program([5.0, 4.0], [[6.0, 4.0], [1.0, 2.0], [-1.0, 1.0]], [24.0, 6.0, 1.0], [0, 1])",
        doc: "Depth-first mixed-integer branch-and-bound over replay-checked Bland-pivot LP relaxations; complete search returns a global bounded optimum, node exhaustion returns an incumbent/bound/gap, and relaxation unboundedness is not promoted to an integer proof.",
    },
    NativeSignature {
        module: NativeModule::Equation,
        name: "mip",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "optimization",
        arity: Arity { min: 4, max: Some(5) },
        params: &[
            ("objective", ArgDomain::NumericIterable),
            ("coefficients", ArgDomain::Any),
            ("rhs", ArgDomain::NumericIterable),
            ("integer_indices", ArgDomain::ExactIntIterable),
            ("max_nodes", ArgDomain::Int),
        ],
        keywords: KeywordPolicy::Rejected,
        domain: "alias of mixed_integer_program over the same bounded finite dense mixed-integer standard form",
        returns: ReturnKind::OptimizationProgram,
        shape: ShapeBehavior::Optimization,
        effects: &[],
        example: "mip([1.0], [[1.0]], [2.5], [0])",
        doc: "Alias of mixed_integer_program with identical branch order, LP relaxation, status, incumbent, bound, relative-gap, and work-limit semantics.",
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
    equation_science(
        "eig",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareEigenPair,
        ShapeBehavior::Decomposition,
        "finite Hermitian non-empty square dense real or complex matrix in the same bounded checked domain as eigh",
        "eig([[2.0, 1.0], [1.0, 3.0]])",
        "General spelling currently qualified to the symmetric/Hermitian eigendecomposition contract; nonsymmetric matrices fail typed.",
    ),
    equation_science(
        "eigenvalues",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::Vector,
        ShapeBehavior::Decomposition,
        "finite Hermitian non-empty square dense real or complex matrix in the same bounded checked domain as eigh",
        "eigenvalues([[2.0, 1.0], [1.0, 3.0]])",
        "Ascending real eigenvalues from the checked symmetric/Hermitian eigendecomposition.",
    ),
    equation_science(
        "eigenvectors",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "finite Hermitian non-empty square dense real or complex matrix in the same bounded checked domain as eigh",
        "eigenvectors([[2.0, 1.0], [1.0, 3.0]])",
        "Normalized eigenvector columns from the checked symmetric/Hermitian eigendecomposition.",
    ),
    equation_science(
        "spectrum",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::Vector,
        ShapeBehavior::Decomposition,
        "same checked symmetric/Hermitian matrix domain as eigenvalues",
        "spectrum([[2.0, 1.0], [1.0, 3.0]])",
        "Alias of eigenvalues over the qualified symmetric/Hermitian domain.",
    ),
    equation_science(
        "spec",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::Vector,
        ShapeBehavior::Decomposition,
        "same checked symmetric/Hermitian matrix domain as eigenvalues",
        "spec([[2.0, 1.0], [1.0, 3.0]])",
        "Compact alias of eigenvalues over the qualified symmetric/Hermitian domain.",
    ),
    equation_science(
        "image",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "finite nonempty rank-2 dense real or complex matrix in the bounded reduced-SVD domain",
        "image([[1.0, 2.0], [2.0, 4.0]])",
        "Orthonormal column-space basis selected with the same scale-relative threshold as rank.",
    ),
    equation_science(
        "im",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "same checked reduced-SVD column-space domain as image",
        "im([[1.0, 2.0], [2.0, 4.0]])",
        "Compact alias of image.",
    ),
    equation_science(
        "span",
        "linalg",
        &[("vectors", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "finite vectors supplied as columns of one nonempty rank-2 dense real or complex matrix",
        "span([[1.0, 2.0], [2.0, 4.0]])",
        "Orthonormal basis for the span of the supplied matrix columns.",
    ),
    equation_science(
        "nullspace",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "finite nonempty square or tall dense real or complex matrix in the bounded reduced-SVD domain",
        "nullspace([[1.0, 2.0], [2.0, 4.0]])",
        "Orthonormal kernel basis from right singular vectors; wide matrices fail typed until a full-SVD kernel is available.",
    ),
    equation_science(
        "ker",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "same checked square-or-tall reduced-SVD domain as nullspace",
        "ker([[1.0, 2.0], [2.0, 4.0]])",
        "Compact alias of nullspace.",
    ),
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
    equation_science(
        "determinant",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareScalar,
        ShapeBehavior::Reduction,
        "alias of det over the same checked finite real or complex square-matrix domain",
        "determinant([[1.0, 2.0], [3.0, 4.0]])",
        "Descriptive alias of det with identical checked pivoting, dtype, and singular-zero semantics.",
    ),
    equation_science(
        "inverse",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix)],
        ReturnKind::ComplexAwareMatrix,
        ShapeBehavior::Decomposition,
        "alias of inv over the same checked finite real or complex non-singular square-matrix domain",
        "inverse([[4.0, 7.0], [2.0, 6.0]])",
        "Descriptive alias of inv with identical conditioning and reconstruction gates.",
    ),
    equation_science(
        "linalg.solve",
        "linalg",
        &[("matrix", ArgDomain::DenseMatrix), ("rhs", ArgDomain::Any)],
        ReturnKind::ComplexAwareVector,
        ShapeBehavior::Contraction,
        "alias of solve over the same checked finite real or complex square system",
        "linalg.solve([[2.0, 0.0], [0.0, 4.0]], [2.0, 8.0])",
        "Qualified alias of solve with identical pivoting, conditioning, and residual gates.",
    ),
    equation_science(
        "transpose",
        "linalg",
        &[("matrix", ArgDomain::DenseRealMatrix)],
        ReturnKind::Matrix,
        ShapeBehavior::Decomposition,
        "finite dense real matrix or vector under the bounded matrix-element ceiling",
        "transpose([[1.0, 2.0], [3.0, 4.0]])",
        "Transpose a bounded dense real matrix; rank-one vectors retain their one-dimensional representation.",
    ),
    equation_science(
        "adjoint",
        "linalg",
        &[("matrix", ArgDomain::DenseRealMatrix)],
        ReturnKind::Matrix,
        ShapeBehavior::Decomposition,
        "finite dense real matrix or vector; on this bounded real lane the adjoint equals the transpose",
        "adjoint([[1.0, 2.0], [3.0, 4.0]])",
        "Conjugate-transpose spelling for the bounded real lane; complex adjoints remain explicitly unsupported.",
    ),
    NativeSignature {
        module: NativeModule::Equation,
        name: "norm",
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "linalg",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("values", ArgDomain::NumericIterable), ("p", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "finite non-empty dense real vector and optional finite p norm supported by the equation norm kernel",
        returns: ReturnKind::Float,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "norm([3.0, 4.0])",
        doc: "Function spelling of the checked equation vector norm; omitted p selects the Euclidean norm.",
    },
    equation_science(
        "inner",
        "linalg",
        &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)],
        ReturnKind::Float,
        ShapeBehavior::Reduction,
        "equal-length finite dense real vectors under the bounded vector-element ceiling",
        "inner([1.0, 2.0], [3.0, 4.0])",
        "Function spelling of the bounded dense-real inner product.",
    ),
    equation_science(
        "outer",
        "linalg",
        &[("left", ArgDomain::NumericIterable), ("right", ArgDomain::NumericIterable)],
        ReturnKind::Matrix,
        ShapeBehavior::Constructor,
        "finite dense real vectors whose output shape and multiplication work fit the matrix ceilings",
        "outer([1.0, 2.0], [3.0, 4.0])",
        "Bounded dense-real outer product.",
    ),
    equation_science(
        "kron",
        "linalg",
        &[("left", ArgDomain::DenseRealMatrix), ("right", ArgDomain::DenseRealMatrix)],
        ReturnKind::Matrix,
        ShapeBehavior::Constructor,
        "finite dense real matrices whose Kronecker shape and multiplication work fit the matrix ceilings",
        "kron([[1.0, 2.0]], [[3.0], [4.0]])",
        "Function spelling of the bounded dense-real Kronecker product.",
    ),
    equation_science(
        "hadamard",
        "linalg",
        &[("left", ArgDomain::DenseRealMatrix), ("right", ArgDomain::DenseRealMatrix)],
        ReturnKind::Matrix,
        ShapeBehavior::ElementwiseBinary,
        "equal-shape finite dense real matrices under the bounded matrix-element ceiling",
        "hadamard([[1.0, 2.0]], [[3.0, 4.0]])",
        "Function spelling of the bounded dense-real elementwise matrix product.",
    ),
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
const fn equation_science(
    name: &'static str,
    family: &'static str,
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
        family,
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

/// Registry row for a pinned external CAS operation. Every result is
/// unverified producer evidence; resource and parser bounds are shared.
const fn cas_op(
    name: &'static str,
    params: &'static [(&'static str, ArgDomain)],
    arity: usize,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Cas,
        name,
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "symbolic_algebra",
        arity: Arity {
            min: arity,
            max: Some(arity),
        },
        params,
        keywords: KeywordPolicy::Rejected,
        domain: "safe non-evaluating mathematical expression grammar; 64 KiB per text argument, 10,000 AST nodes, depth 128, 16,384-bit literals, 256 KiB request, 1 MiB response, 512 MiB process-group RSS where host accounting is available, and 15 s per request; exact CPython 3.12.12 plus SymPy 1.14.0; governed runs deny until a production-confined subprocess runner exists",
        returns: ReturnKind::Domain("CasResult"),
        shape: ShapeBehavior::ScalarOnly,
        effects: &["proc.run"],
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

/// Row constructor for immutable equation-scope constants.
const fn equation_constant(
    name: &'static str,
    returns: ReturnKind,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Constant,
        availability: Availability::EquationOnly,
        family: "constants",
        arity: Arity {
            min: 0,
            max: Some(0),
        },
        params: &[],
        keywords: KeywordPolicy::Rejected,
        domain: "immutable equation-scope constant; not callable",
        returns,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example,
        doc,
    }
}

/// Row constructor for elementwise equation-scope unary functions.
const fn equation_elementary_unary(name: &'static str, example: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "elementary",
        arity: Arity {
            min: 1,
            max: Some(1),
        },
        params: &[("value", ArgDomain::Any)],
        keywords: KeywordPolicy::Rejected,
        domain: "one finite numeric, symbolic, or supported dense/domain value",
        returns: ReturnKind::Any,
        shape: ShapeBehavior::Elementwise,
        effects: &[],
        example,
        doc: "Bounded elementary equation function with typed non-finite failure.",
    }
}

/// Row constructor for elementwise equation-scope binary functions.
const fn equation_elementary_binary(name: &'static str, example: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Equation,
        name,
        kind: MemberKind::Function,
        availability: Availability::EquationOnly,
        family: "elementary",
        arity: Arity {
            min: 2,
            max: Some(2),
        },
        params: &[("left", ArgDomain::Number), ("right", ArgDomain::Number)],
        keywords: KeywordPolicy::Rejected,
        domain: "two finite real numeric scalars",
        returns: ReturnKind::Float,
        shape: ShapeBehavior::ScalarOnly,
        effects: &[],
        example,
        doc: "Bounded binary elementary equation function with typed non-finite failure.",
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

const fn domain_predicate(
    name: &'static str,
    example: &'static str,
    doc: &'static str,
) -> NativeSignature {
    domain_builtin(
        name,
        Arity {
            min: 1,
            max: Some(1),
        },
        &[("value", ArgDomain::Any)],
        "one runtime value; values outside the predicate's scientific domain return false",
        ReturnKind::Bool,
        ShapeBehavior::ScalarOnly,
        example,
        doc,
    )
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
pub fn all() -> impl Iterator<Item = &'static NativeSignature> {
    NATIVE_SIGNATURES
        .iter()
        .chain(TENSOR_RECEIVER_SIGNATURES.iter())
}

// Receiver contracts are views of the same builtin rows, derived from the
// actual forwarding table. There is no second hand-maintained tensor schema.
static TENSOR_RECEIVER_SIGNATURES: std::sync::LazyLock<Vec<NativeSignature>> =
    std::sync::LazyLock::new(|| {
        crate::calls::TENSOR_METHODS
            .iter()
            .map(|(method, builtin)| {
                let mut row = *NATIVE_SIGNATURES
                    .iter()
                    .find(|row| row.module == NativeModule::Builtin && row.name == *builtin)
                    .expect("every tensor forward has a builtin schema");
                row.module = NativeModule::Receiver("Tensor.");
                row.name = method;
                if *builtin == "map" {
                    row.arity = Arity {
                        min: 1,
                        max: Some(1),
                    };
                    row.params = &row.params[..1];
                    row.example = "tensor([1.0, 2.0]).map(lambda x: x + 1.0)";
                } else {
                    row.arity = Arity {
                        min: 0,
                        max: Some(0),
                    };
                    row.params = &[];
                    if let KeywordPolicy::Only(allowed) = row.keywords {
                        if allowed.first() == Some(&"start") {
                            row.keywords = KeywordPolicy::Only(&allowed[1..]);
                        }
                    }
                    row.example = match *method {
                        "sum" => "tensor([1.0, 2.0]).sum()",
                        "mean" => "tensor([1.0, 2.0]).mean()",
                        "product" => "tensor([1.0, 2.0]).product()",
                        "prod" => "tensor([1.0, 2.0]).prod()",
                        "min" => "tensor([1.0, 2.0]).min()",
                        "max" => "tensor([1.0, 2.0]).max()",
                        "argmin" => "tensor([1.0, 2.0]).argmin()",
                        "argmax" => "tensor([1.0, 2.0]).argmax()",
                        "all" => "tensor([true, false]).all()",
                        "any" => "tensor([true, false]).any()",
                        _ => unreachable!("forwarding table contains only implemented reductions"),
                    };
                }
                row
            })
            .collect()
    });

// Derived once from the sole schema table; hot native calls do not scan every
// unrelated namespace/receiver signature or allocate qualified names.
static SIGNATURE_INDEX: std::sync::LazyLock<
    std::collections::HashMap<(&'static str, &'static str), &'static NativeSignature>,
> = std::sync::LazyLock::new(|| {
    let mut index = std::collections::HashMap::with_capacity(
        NATIVE_SIGNATURES.len() + crate::calls::TENSOR_METHODS.len(),
    );
    for signature in all() {
        assert!(
            index
                .insert((signature.module.label(), signature.name), signature)
                .is_none(),
            "duplicate native signature {}",
            signature.qualified_name()
        );
    }
    index
});

fn indexed_member(module: &str, name: &str) -> Option<&'static NativeSignature> {
    SIGNATURE_INDEX.get(&(module, name)).copied()
}

/// Signatures in one namespace.
pub fn members(module: NativeModule) -> impl Iterator<Item = &'static NativeSignature> {
    all().filter(move |signature| signature.module == module)
}

/// Discover reflection groups from the one schema, including native receivers.
pub fn modules() -> impl Iterator<Item = NativeModule> {
    all()
        .map(|row| row.module)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
}

pub fn ambient_namespace_names() -> &'static [&'static str] {
    crate::prelude::NAMESPACES
}

/// The `math.` member with this name, if registered.
pub fn math_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("math", name)
}

/// The `lean.` adapter member with this name, if registered.
pub fn lean_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("lean", name)
}

/// The `smt.` adapter member with this name, if registered.
pub fn smt_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("smt", name)
}
/// The `cas.` adapter member with this name, if registered.
pub fn cas_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("cas", name)
}

/// The `latex.` renderer member with this name, if registered.
pub fn latex_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("latex", name)
}

/// The `python.` bridge member with this name, if registered.
pub fn python_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("python", name)
}

/// The free-builtin member with this name, if registered.
pub fn builtin_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("builtins", name)
}

/// Resolve a native namespace without allocating a qualified-name string.
pub fn namespace_member(namespace: &str, name: &str) -> Option<&'static NativeSignature> {
    indexed_member(namespace, name)
        .or_else(|| indexed_member(namespace, "*"))
        .filter(|row| {
            !matches!(
                row.module,
                NativeModule::Builtin | NativeModule::Equation | NativeModule::Receiver(_)
            )
        })
}

/// Concrete implemented functions which may supplement an embedded source module.
/// This is an export view of the registry, not a second dispatch/alias table.
pub fn runtime_namespace_functions(
    namespace: &str,
) -> impl Iterator<Item = &'static NativeSignature> + '_ {
    all().filter(move |row| {
        row.module.label() == namespace
            && !matches!(
                row.module,
                NativeModule::Builtin | NativeModule::Equation | NativeModule::Receiver(_)
            )
            && row.kind == MemberKind::Function
            && row.availability == Availability::Runtime
            && row.name != "*"
    })
}

/// Receiver rows describe arguments after the implicit receiver.
pub fn receiver_member(receiver: &str, name: &str) -> Option<&'static NativeSignature> {
    indexed_member(receiver, name).filter(|row| matches!(row.module, NativeModule::Receiver(_)))
}

pub fn physics_member(kind: &str, name: &str) -> Option<&'static NativeSignature> {
    let receiver = match kind {
        "network" => "physics.network",
        "field" => "physics.field",
        "particles" => "physics.particles",
        "group" => "physics.group",
        _ => return None,
    };
    receiver_member(receiver, name)
}

/// Real ambient dispatch enumeration, including aliases, for reverse parity.
pub fn runtime_builtin_names() -> &'static [&'static str] {
    crate::prelude::BUILTINS
}

pub fn runtime_physics_method_names(kind: &str) -> impl Iterator<Item = &'static str> {
    crate::physics::method_names(kind)
}

pub fn runtime_tensor_methods() -> &'static [(&'static str, &'static str)] {
    crate::calls::TENSOR_METHODS
}

/// The equation-block operator with this name, if registered.
pub fn equation_member(name: &str) -> Option<&'static NativeSignature> {
    indexed_member("equation", name)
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
pub(crate) fn bounded_edit_distance(a: &str, b: &str, cap: usize) -> Option<usize> {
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
    names.extend(
        crate::prelude::MATH_KERNEL_NAMES
            .iter()
            .map(|name| (*name, "kernel")),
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

/// Whether static checking and ambient LSP completion both expose this
/// registry-backed free builtin.
pub fn is_statically_routed_builtin(name: &str) -> bool {
    builtin_member(name).is_some()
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
            if signature.kind == MemberKind::Constant {
                assert_eq!(signature.arity.max, Some(0), "{name}: callable constant");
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
            .filter(|signature| signature.family == "linalg")
            .map(|signature| signature.name)
            .collect();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "adjoint",
                "cholesky",
                "cond",
                "condition_number",
                "det",
                "determinant",
                "eig",
                "eigenvalues",
                "eigenvectors",
                "eigh",
                "hadamard",
                "inner",
                "im",
                "image",
                "inv",
                "inverse",
                "kron",
                "ker",
                "least_squares",
                "linalg.solve",
                "lstsq",
                "lu",
                "matmul",
                "matrix_exp",
                "matrix_log",
                "matrix_sqrt",
                "matvec",
                "norm",
                "nullspace",
                "outer",
                "pinv",
                "pseudoinverse",
                "qr",
                "rank",
                "span",
                "spec",
                "spectrum",
                "solve",
                "svd",
                "tr",
                "trace",
                "transpose",
            ])
        );
    }
    #[test]
    fn equation_geometry_topology_registry_is_complete() {
        let names = all()
            .filter(|signature| matches!(signature.family, "geometry" | "manifolds" | "topology"))
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "aff",
                "affine_hull",
                "angle",
                "betti_numbers",
                "conv",
                "convex_hull",
                "coordinate_transform",
                "curl",
                "d",
                "distance",
                "div",
                "divergence",
                "euler_characteristic",
                "field.gradient",
                "geodesic",
                "laplacian",
                "simplicial_topology",
                "sphere.distance",
                "sphere.exp",
                "sphere.log",
                "sphere.project",
                "sphere.tangent",
                "vol",
                "volume",
            ])
        );
        assert_eq!(
            equation_member("geodesic").unwrap().signature(),
            "geodesic(start, target, radius, segments) -> Matrix"
        );
        assert_eq!(
            equation_member("simplicial_topology").unwrap().signature(),
            "simplicial_topology(facets) -> tuple[list[int], list[int], int]"
        );
        assert!(equation_member("sphere.log")
            .unwrap()
            .domain
            .contains("non-antipodal"));
    }

    #[test]
    fn equation_discrete_registry_is_complete() {
        let names = all()
            .filter(|signature| signature.family == "discrete")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "coloring",
                "combinations",
                "connected_components",
                "finite_difference",
                "graph_laplacian",
                "integer_partitions",
                "matching",
                "max_flow",
                "mobius_inversion",
                "orbit",
                "permutations",
                "recurrence",
                "shortest_path",
                "stirling_numbers",
            ])
        );
        assert_eq!(
            equation_member("combinations").unwrap().signature(),
            "combinations(values, choose) -> list[list[int]]"
        );
        assert_eq!(
            equation_member("shortest_path").unwrap().signature(),
            "shortest_path(adjacency, source, target) -> tuple[float, list[int]]"
        );
        assert_eq!(
            equation_member("orbit").unwrap().signature(),
            "orbit(update, initial, steps) -> Matrix"
        );
        assert!(equation_member("coloring")
            .unwrap()
            .doc
            .contains("no minimum-color claim"));
    }

    #[test]
    fn equation_category_type_registry_is_complete() {
        let names = all()
            .filter(|signature| signature.family == "category_type")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "category_compose",
                "category_hom",
                "category_isomorphisms",
                "category_validate",
                "functor_validate",
                "natural_transformation_validate",
                "stlc_check",
                "stlc_definitional_equal",
                "stlc_normalize",
                "stlc_type",
            ])
        );
        assert_eq!(
            equation_member("category_hom").unwrap().signature(),
            "category_hom(category, source, target) -> list[int]"
        );
        assert_eq!(
            equation_member("stlc_normalize").unwrap().signature(),
            "stlc_normalize(term, max_steps) -> any"
        );
        assert!(equation_member("category_validate")
            .unwrap()
            .doc
            .contains("associativity"));
    }

    #[test]
    fn equation_constraint_registry_is_complete() {
        let names = all()
            .filter(|signature| signature.family == "constraints")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            std::collections::BTreeSet::from(["csp", "sat", "solve_constraints"])
        );
        assert_eq!(
            equation_member("solve_constraints").unwrap().signature(),
            "solve_constraints(domains, relations, max_solutions) -> list[list[int]]"
        );
        assert!(equation_member("csp")
            .unwrap()
            .doc
            .contains("canonical lexicographic order"));
    }

    #[test]
    fn builtin_unit_registry_is_complete() {
        for name in [
            "Quantity",
            "dimension",
            "dimension_check",
            "simplify_unit",
            "base_units",
            "derived_units",
            "unit_prefix",
            "quantity_uncertainty",
            "physical_constant",
        ] {
            let signature =
                builtin_member(name).unwrap_or_else(|| panic!("missing unit builtin `{name}`"));
            assert_eq!(signature.family, "domain");
        }
        assert_eq!(
            builtin_member("dimension").unwrap().signature(),
            "dimension(value) -> list[int]"
        );
        assert!(builtin_member("physical_constant")
            .unwrap()
            .doc
            .contains("CODATA 2018"));
    }

    #[test]
    fn equation_sparse_linalg_registry_is_complete() {
        let names: std::collections::BTreeSet<_> = all()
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
            .filter(|signature| signature.family == "optimization")
            .map(|signature| signature.name)
            .collect();
        assert_eq!(
            names,
            std::collections::BTreeSet::from([
                "linear_program",
                "lp",
                "mip",
                "mixed_integer_program",
                "nlp",
                "nonlinear_program",
                "qp",
                "quadratic_program",
            ])
        );
        assert_eq!(
            equation_member("quadratic_program").unwrap().signature(),
            "quadratic_program(quadratic, linear, coefficients, rhs, max_active_sets?) -> OptimizationResult"
        );
        assert_eq!(
            equation_member("nonlinear_program").unwrap().signature(),
            "nonlinear_program(objective, initial, lower, upper, max_iterations, tolerance, method) -> OptimizationResult"
        );
        assert_eq!(
            equation_member("mixed_integer_program").unwrap().signature(),
            "mixed_integer_program(objective, coefficients, rhs, integer_indices, max_nodes?) -> OptimizationResult"
        );
    }

    #[test]
    fn equation_differential_equation_registry_is_typed_and_complete() {
        assert_eq!(
            equation_member("ode").unwrap().signature(),
            "ode(rhs, t0, y0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]"
        );
        assert_eq!(
            equation_member("dae").unwrap().signature(),
            "dae(residual, t0, y0, ydot0, t1, rtol, atol, max_steps, params, method) -> tuple[Approx[Vec], int, int]"
        );
        for (name, signature) in [
            (
                "poisson",
                "poisson(source, x0, x1, left, right) -> Approx[Vec]",
            ),
            (
                "heat_equation",
                "heat_equation(initial, diffusivity, dx, dt, steps, left, right) -> Approx[Vec]",
            ),
            (
                "wave_equation",
                "wave_equation(initial, velocity, wave_speed, dx, dt, steps, left, right) -> Approx[Vec]",
            ),
        ] {
            assert_eq!(equation_member(name).unwrap().signature(), signature);
        }
    }

    #[test]
    fn equation_number_theory_registry_is_complete() {
        let names = all()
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
            .filter(|signature| signature.family == "interpolation")
            .map(|signature| signature.name)
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(
            names,
            INTERPOLATION_EQUATION_NAMES.iter().copied().collect()
        );
        // The family has three genuinely different argument shapes, and the
        // previous blanket `param_domain(1) == NumericIterable` was false for
        // three of the nine members. Pin the real shapes instead: `bspline`'s
        // second argument is a spline DEGREE and `resample`'s is an output
        // COUNT (both integers), while `rbf_interpolate` is multivariate and
        // takes its sample points as a matrix.
        const EXPECTED: &[(&str, ArgDomain, ArgDomain)] = &[
            ("bspline", ArgDomain::NumericIterable, ArgDomain::Int),
            (
                "cubic_spline",
                ArgDomain::NumericIterable,
                ArgDomain::NumericIterable,
            ),
            (
                "interpolate",
                ArgDomain::NumericIterable,
                ArgDomain::NumericIterable,
            ),
            (
                "linear_interpolate",
                ArgDomain::NumericIterable,
                ArgDomain::NumericIterable,
            ),
            (
                "nearest_interpolate",
                ArgDomain::NumericIterable,
                ArgDomain::NumericIterable,
            ),
            (
                "polynomial_interpolate",
                ArgDomain::NumericIterable,
                ArgDomain::NumericIterable,
            ),
            (
                "rbf_interpolate",
                ArgDomain::DenseRealMatrix,
                ArgDomain::NumericIterable,
            ),
            ("resample", ArgDomain::NumericIterable, ArgDomain::Int),
            (
                "spline",
                ArgDomain::NumericIterable,
                ArgDomain::NumericIterable,
            ),
        ];
        // Every member is covered, so adding one without a shape fails here.
        assert_eq!(
            EXPECTED.iter().map(|(name, ..)| *name).collect::<Vec<_>>(),
            INTERPOLATION_EQUATION_NAMES.to_vec()
        );
        for (name, first, second) in EXPECTED {
            let signature = equation_member(name).unwrap();
            assert_eq!(signature.param_domain(0), *first, "{name} argument 0");
            assert_eq!(signature.param_domain(1), *second, "{name} argument 1");
        }
        assert_eq!(
            equation_member("interpolate").unwrap().param_domain(2),
            ArgDomain::Number
        );
    }

    #[test]
    fn equation_rounding_registry_is_complete() {
        let names = all()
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
        for signature in all().filter(|signature| signature.family == "distributions") {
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
