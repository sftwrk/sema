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
            NativeModule::Builtin | NativeModule::Equation => "",
        }
    }

    /// Stable label for docs/reports.
    pub fn label(self) -> &'static str {
        match self {
            NativeModule::Math => "math",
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
    /// Exact `int` (i64 fast path) only.
    Int,
    /// `Tensor`/`Embedding`, nested numeric list/tuple, or a numeric scalar
    /// (coerced to rank 0).
    TensorLike,
    /// Tensor shape: a nonnegative exact integer or a list/tuple of them.
    Shape,
    /// Iterable of numbers: list, tuple, `Tensor`, or `Embedding`.
    NumericIterable,
    /// Text.
    Text,
    /// Any value; never statically checked.
    Any,
}

impl ArgDomain {
    /// Short docs label.
    pub fn label(self) -> &'static str {
        match self {
            ArgDomain::Number => "number",
            ArgDomain::NumberOrTensor => "number | Tensor",
            ArgDomain::Int => "int",
            ArgDomain::TensorLike => "Tensor | list | number",
            ArgDomain::Shape => "int | list[int]",
            ArgDomain::NumericIterable => "iterable[number]",
            ArgDomain::Text => "str",
            ArgDomain::Any => "any",
        }
    }
}

/// Return/evidence type of a row.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReturnKind {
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
    /// Exactness-following number: `int`/`rational` stay exact, any `float`
    /// input makes the result `float`.
    Number,
    /// A `Tensor`.
    Tensor,
    /// `list[int]`.
    IntList,
    /// Equation-engine matrix value.
    Matrix,
    /// Two-element tuple `(quotient, remainder)` following operand exactness.
    NumberPair,
}

impl ReturnKind {
    /// Type token used in rendered signatures.
    pub fn display(self) -> &'static str {
        match self {
            ReturnKind::Float => "float",
            ReturnKind::ExactInt => "int",
            ReturnKind::Rational => "rational",
            ReturnKind::MatchInput => "float | Tensor",
            ReturnKind::IntOrTensor => "int | Tensor",
            ReturnKind::Number => "int | rational | float",
            ReturnKind::Tensor => "Tensor",
            ReturnKind::IntList => "list[int]",
            ReturnKind::Matrix => "Matrix",
            ReturnKind::NumberPair => "tuple[int | rational | float, int | rational | float]",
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
    /// Binary map: scalar⊗scalar, scalar⊗tensor broadcast, tensor⊗tensor with
    /// exactly equal shapes (typed `ShapeError` otherwise).
    ElementwiseBinary,
    /// Collapses an iterable/tensor to a scalar.
    Reduction,
    /// Builds a new tensor/embedding/rational value.
    Constructor,
    /// Shape-transforming contraction (matrix product).
    Contraction,
    /// Reads metadata without mapping values.
    Introspection,
    /// Differential operator over free scalar variables (equation engine).
    Differential,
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
            ShapeBehavior::Introspection => "introspection",
            ShapeBehavior::Differential => "differential",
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
/// constructors, free tensor/embedding builtins, equation operators.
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
    // ---- math: binary elementwise (scalar broadcast; equal tensor shapes) ----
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
        arity: Arity { min: 1, max: Some(1) },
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
        arity: Arity { min: 2, max: Some(2) },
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
        arity: Arity { min: 1, max: Some(1) },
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
    tensor_op(
        NativeModule::Math,
        "tensor",
        &[("data", ArgDomain::TensorLike)],
        Arity { min: 1, max: Some(1) },
        "nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "math.tensor([1.0, 2.0])",
        "Build a Tensor from nested numeric data.",
    ),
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
        keywords: KeywordPolicy::Rejected,
        domain: "non-empty iterable of finite numbers",
        returns: ReturnKind::Number,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "math.mean([1.0, 2.0, 4.0])",
        doc: "Mean; exact rational for exact inputs, float once any float enters.",
    },
    NativeSignature {
        module: NativeModule::Math,
        name: "sum",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("values", ArgDomain::NumericIterable), ("start", ArgDomain::Number)],
        keywords: KeywordPolicy::Only(&["start"]),
        domain: "iterable of finite numbers, plus an optional start value",
        returns: ReturnKind::Number,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "math.sum([1, 2, 3], start=4)",
        doc: "Sum; exact for exact inputs, float once any float enters.",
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
    // ---- free builtins: tensor/embedding ops ----
    tensor_op(
        NativeModule::Builtin,
        "tensor",
        &[("data", ArgDomain::TensorLike)],
        Arity { min: 1, max: Some(1) },
        "nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements",
        ReturnKind::Tensor,
        ShapeBehavior::Constructor,
        "tensor([1.0, 2.0])",
        "Build a Tensor from nested numeric data.",
    ),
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
        keywords: KeywordPolicy::Rejected,
        domain: "non-empty iterable of finite numbers",
        returns: ReturnKind::Number,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "mean([1.0, 2.0, 4.0])",
        doc: "Mean; exact rational for exact inputs, float once any float enters.",
    },
    NativeSignature {
        module: NativeModule::Builtin,
        name: "sum",
        kind: MemberKind::Function,
        availability: Availability::Runtime,
        family: "reduction",
        arity: Arity { min: 1, max: Some(2) },
        params: &[("values", ArgDomain::NumericIterable), ("start", ArgDomain::Number)],
        keywords: KeywordPolicy::Only(&["start"]),
        domain: "iterable of finite numbers, plus an optional start value",
        returns: ReturnKind::Number,
        shape: ShapeBehavior::Reduction,
        effects: &[],
        example: "sum([1, 2, 3], start=4)",
        doc: "Sum; exact for exact inputs, float once any float enters.",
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
    // ---- equation-block differential operators (never `math.<name>`) ----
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
        arity: Arity { min: 1, max: Some(1) },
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
        arity: Arity { min: 2, max: Some(2) },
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
        arity: Arity { min: 1, max: Some(1) },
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

/// Row constructor for `math.` constants.
const fn constant(name: &'static str, example: &'static str, doc: &'static str) -> NativeSignature {
    NativeSignature {
        module: NativeModule::Math,
        name,
        kind: MemberKind::Constant,
        availability: Availability::Runtime,
        family: "constant",
        arity: Arity { min: 0, max: Some(0) },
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
            equation_member("jacobian").unwrap().signature(),
            "jacobian(target) -> Matrix"
        );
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
