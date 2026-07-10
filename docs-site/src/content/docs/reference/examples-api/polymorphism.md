---
title: "polymorphism"
description: "Traits, enums, and generics — Sema polymorphism without classes or inheritance."
sidebar:
  order: 20
---

> Traits, enums, and generics — Sema polymorphism without classes or inheritance.

Run it from `sema/`:

```bash
sema check examples/polymorphism
SEMA_STRICT=1 sema run examples/polymorphism
sema assure examples/polymorphism --grade silver
```

## Source

### `src/main.sema`

```sema
"""Polymorphism worked example (§3.9).

Demonstrates the whole trait trio and a functional pipeline in one runnable
program on the deterministic mock engine:

- a **struct conforming via the header list** (`Version`),
- a **struct conforming out of line** with `impl Ord for Money` (retrofit),
- an **enum conforming to the same trait** (`Severity`), defaults grafted too,
- a **bounded generic** `maximum[T: Ord]` reused across all three,
- **default methods** (`less`/`max2`/`clamp`) derived from one `compare`,
- a **supertrait** obligation (`Ord` requires `Eq`),
- **trait objects**: a heterogeneous `list[Renderer]` dispatched dynamically,
  with `is` narrowing (open-world polymorphism — see `plugins.sema`),
- **functional style**: immutable bindings, a comprehension, conditional
  expressions."""

from polymorphism.order import Ord, maximum
from polymorphism.plugins import Text, Bullet, Rule, render_all, count_rules

struct Version (Ord):
    """Ordered by major, then minor."""
    major: int
    minor: int
    def compare(self, other: Version) -> int !{}:
        return (self.major - other.major) if self.major != other.major else (self.minor - other.minor)

# Out-of-line conformance: `Money` is declared plainly, then retrofitted to
# `Ord` — the same defaults graft on as if listed in the header.
struct Money:
    minor_units: int

impl Ord for Money:
    def compare(self, other: Money) -> int !{}:
        return self.minor_units - other.minor_units

# An enum conforms to the very same trait; `less`/`max2`/`clamp` graft onto it.
enum Severity (Ord):
    low
    medium
    high
    def rank(self) -> int !{}:
        return 0 if self == Severity.low else (1 if self == Severity.medium else 2)
    def compare(self, other: Severity) -> int !{}:
        return self.rank() - other.rank()

def main() -> str !{}:
    # Bounded generic over a user struct.
    versions = [Version(major=1, minor=4), Version(major=2, minor=0), Version(major=1, minor=9)]
    latest = maximum(versions)

    # Retrofitted struct + a functional comprehension using a default method.
    prices = [Money(minor_units=1299), Money(minor_units=999), Money(minor_units=1799)]
    dearest = maximum(prices)
    cheaper = [p.minor_units for p in prices if p.less(dearest)]

    # Enum ordering through the grafted defaults.
    top = maximum([Severity.low, Severity.high, Severity.medium])

    # `clamp` is a default method that calls other defaults.
    clamped = Version(major=5, minor=0).clamp(Version(major=1, minor=0), latest)

    # Trait objects: one list, three concrete types, dynamic dispatch + `is`.
    doc = [Text(body="Report"), Rule(width=4), Bullet(item="alpha"), Bullet(item="beta")]
    rendered = render_all(doc)
    rules = count_rules(doc)

    summary = f"latest={latest.major}.{latest.minor} dearest={dearest.minor_units} cheaper={cheaper} top={top.name} clamped={clamped.major}.{clamped.minor} rendered={rendered} rules={rules}"
    print(summary)
    return summary
```

### `src/order.sema`

```sema
"""Reusable ordering vocabulary (§3.9).

`Ord` is built on the supertrait `Eq`. A conforming type supplies a single
required method — `compare` — and inherits every other operation as a *default
method*: `less`, `eq`, `max2`, and `clamp` are written once here and grafted
onto every type that conforms, with the type's own definition winning if it
provides one. `maximum` is a *bounded generic*: it works for any `T` that is
`Ord`, using only the trait's surface."""

pub trait Eq:
    """Equality by value."""
    def eq(self, other: Self) -> bool !{}

pub trait Ord (Eq):
    """A total order. Supply `compare`; the rest is provided for free."""
    def compare(self, other: Self) -> int !{}

    # --- default (provided) methods: written once, reused by every conformer ---
    def less(self, other: Self) -> bool !{}:
        return self.compare(other) < 0

    def eq(self, other: Self) -> bool !{}:
        return self.compare(other) == 0

    def max2(self, other: Self) -> Self !{}:
        return other if self.less(other) else self

    def clamp(self, lo: Self, hi: Self) -> Self !{}:
        return lo if self.less(lo) else (hi if hi.less(self) else self)

# Bounded generic (§3.9): `[T: Ord]` is erased at runtime, but the bound is the
# declared obligation that the element type provides `Ord`, so the body may use
# `max2`. Works uniformly for structs and enums that conform.
pub def maximum[T: Ord](xs: list[T]) -> T !{}:
    mut best = xs[0]
    for x in xs:
        best = best.max2(x)
    return best
```

### `src/plugins.sema`

```sema
"""Trait objects (§3.9) — open-world polymorphism.

A `Renderer` trait with several unrelated concrete implementations, held
together in one `list[Renderer]` and dispatched dynamically. This is the pattern
classes use *inheritance* for (a heterogeneous collection behind an interface),
done with traits + dynamic dispatch instead — third parties can add new
`Renderer`s without touching a central `enum`. `is` recovers the concrete type
when open-world code needs it."""

pub trait Renderer:
    """Anything that can render itself to a line of text."""
    def render(self) -> str

pub struct Text (Renderer):
    body: str
    def render(self) -> str !{}:
        return self.body

pub struct Bullet (Renderer):
    item: str
    def render(self) -> str !{}:
        return f"- {self.item}"

pub struct Rule (Renderer):
    width: int
    def render(self) -> str !{}:
        return "-" * self.width

# A heterogeneous collection behind the trait, dispatched dynamically: each
# element is a different concrete type, resolved at the call site by its runtime
# type. No `enum`, no shared base class.
pub def render_all(items: list[Renderer]) -> str !{}:
    lines = [it.render() for it in items]
    return "|".join(lines)

# `is` narrowing: open-world code can still ask a value's concrete type or test
# trait conformance.
pub def count_rules(items: list[Renderer]) -> int !{}:
    mut n = 0
    for it in items:
        n = n + (1 if it is Rule else 0)
    return n
```

## Reflected API

# `main`

Polymorphism worked example (§3.9).

Demonstrates the whole trait trio and a functional pipeline in one runnable
program on the deterministic mock engine:

- a **struct conforming via the header list** (`Version`),
- a **struct conforming out of line** with `impl Ord for Money` (retrofit),
- an **enum conforming to the same trait** (`Severity`), defaults grafted too,
- a **bounded generic** `maximum[T: Ord]` reused across all three,
- **default methods** (`less`/`max2`/`clamp`) derived from one `compare`,
- a **supertrait** obligation (`Ord` requires `Eq`),
- **trait objects**: a heterogeneous `list[Renderer]` dispatched dynamically,
  with `is` narrowing (open-world polymorphism — see `plugins.sema`),
- **functional style**: immutable bindings, a comprehension, conditional
  expressions.

# `struct Version`

Ordered by major, then minor.

**Fields**

| field | type | descriptor |
|---|---|---|
| `major` | `int` |  |
| `minor` | `int` |  |

# `struct Money`

**Fields**

| field | type | descriptor |
|---|---|---|
| `minor_units` | `int` |  |

# `enum Severity`

**Variants**

- `low`
- `medium`
- `high`

# `def main`

```sema
def main() -> str !{}
```

**Returns** `str`

**Effects** `!{}`



# native builtins

Ambient constructors and tensor/embedding builtins — no import required.

# rational

## `QQ(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `QQ(1, 3)`

## `Rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `Rational(2, 4)`

## `rational(value, denominator?) -> rational`

Exact rational constructor: canonical coprime form, positive denominator.

- domain: one finite number (exact binary-rational conversion for floats), or int numerator and nonzero int denominator
- shape: constructor
- returns: `rational`
- example: `rational(0.5)`

# tensor

## `tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `tensor([1.0, 2.0])`

## `matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `matmul(eye(2), ones([2, 2]))`

## `dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `dot(tensor([1.0, 2.0]), tensor([3.0, 4.0]))`

## `zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `zeros([2, 3])`

## `ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `ones(3)`

## `eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `eye(2)`

## `arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `arange(4)`

## `shape(value) -> list[int]`

Dimensions of a tensor as a list of ints.

- domain: a Tensor/Embedding/list (scalars report [])
- shape: introspection
- returns: `list[int]`
- example: `shape(zeros([2, 3]))`

# embedding

## `embed(text) -> Tensor`

Embed text as a rank-1 tensor via the configured embedding seam.

- domain: any string (deterministic hash embedder unless a model is configured)
- shape: constructor
- returns: `Tensor`
- effects: `model.embed`
- example: `embed("sema native registry")`

# reduction

## `mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `mean([1.0, 2.0, 4.0])`

## `sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `sum([1, 2, 3], start=4)`



# equation operators

Differential operators available inside `equation:` blocks (LANGUAGE §5.28) — not `math.` members.

# equation

## `jacobian(target) -> Matrix`

Jacobian matrix ∂f_i/∂x_j via forward-mode dual numbers.

- domain: vector-valued expression over free scalar variables (bounded seed/work)
- shape: differential
- returns: `Matrix`
- example: `jacobian([x^2, x * y])`

## `hessian(target) -> Matrix`

Hessian matrix via central differences of the exact dual gradient.

- domain: scalar expression with &gt;= 1 free variable (bounded cubic work)
- shape: differential
- returns: `Matrix`
- example: `hessian(x^2 + y^2)`



# math (native)

Scientific stdlib namespace — bring it in with `import math` (LANGUAGE §5.32).

# unary

## `math.cos(x) -> float | Tensor`

Cosine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cos(0.5)`

## `math.sin(x) -> float | Tensor`

Sine of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sin(0.5)`

## `math.tan(x) -> float | Tensor`

Tangent of x.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tan(0.5)`

## `math.acos(x) -> float | Tensor`

Arc cosine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acos(0.5)`

## `math.asin(x) -> float | Tensor`

Arc sine, in radians.

- domain: x in [-1, 1]
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asin(0.5)`

## `math.atan(x) -> float | Tensor`

Arc tangent, in radians.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atan(0.5)`

## `math.cosh(x) -> float | Tensor`

Hyperbolic cosine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cosh(0.5)`

## `math.sinh(x) -> float | Tensor`

Hyperbolic sine.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sinh(0.5)`

## `math.tanh(x) -> float | Tensor`

Hyperbolic tangent.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.tanh(0.5)`

## `math.acosh(x) -> float | Tensor`

Inverse hyperbolic cosine.

- domain: x &gt;= 1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.acosh(1.5)`

## `math.asinh(x) -> float | Tensor`

Inverse hyperbolic sine.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.asinh(0.5)`

## `math.atanh(x) -> float | Tensor`

Inverse hyperbolic tangent.

- domain: x in (-1, 1)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.atanh(0.5)`

## `math.exp(x) -> float | Tensor`

e raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp(1.0)`

## `math.exp2(x) -> float | Tensor`

2 raised to x.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.exp2(3.0)`

## `math.expm1(x) -> float | Tensor`

exp(x) - 1, accurate near zero.

- domain: finite real x; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.expm1(0.5)`

## `math.ln(x) -> float | Tensor`

Natural logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.ln(2.0)`

## `math.log2(x) -> float | Tensor`

Base-2 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log2(8.0)`

## `math.log10(x) -> float | Tensor`

Base-10 logarithm.

- domain: x &gt; 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log10(100.0)`

## `math.log1p(x) -> float | Tensor`

ln(1 + x), accurate near zero.

- domain: x &gt; -1
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log1p(0.5)`

## `math.sqrt(x) -> float | Tensor`

Square root.

- domain: x &gt;= 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sqrt(2.0)`

## `math.cbrt(x) -> float | Tensor`

Cube root (defined for negative x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.cbrt(-8.0)`

## `math.abs(x) -> float | Tensor`

Absolute value (float kernel).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.abs(-2.5)`

## `math.fabs(x) -> float | Tensor`

Absolute value (float kernel; alias of abs).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fabs(-2.5)`

## `math.fract(x) -> float | Tensor`

Fractional part (x - trunc(x)).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.fract(2.75)`

## `math.degrees(x) -> float | Tensor`

Radians to degrees.

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.degrees(1.0)`

## `math.rad2deg(x) -> float | Tensor`

Radians to degrees (alias of degrees).

- domain: finite real x (radians)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.rad2deg(1.0)`

## `math.radians(x) -> float | Tensor`

Degrees to radians.

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.radians(180.0)`

## `math.deg2rad(x) -> float | Tensor`

Degrees to radians (alias of radians).

- domain: finite real x (degrees)
- shape: elementwise
- returns: `float | Tensor`
- example: `math.deg2rad(180.0)`

## `math.recip(x) -> float | Tensor`

Reciprocal 1/x.

- domain: x != 0
- shape: elementwise
- returns: `float | Tensor`
- example: `math.recip(4.0)`

## `math.sign(x) -> float | Tensor`

Sign of x as -1.0, 0.0 (signed zero), or 1.0.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sign(-3.5)`

## `math.sgn(x) -> float | Tensor`

Sign of x (alias of sign).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.sgn(-3.5)`

## `math.erf(x) -> float | Tensor`

Gauss error function.

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erf(0.5)`

## `math.erfc(x) -> float | Tensor`

Complementary error function 1 - erf(x).

- domain: finite real x
- shape: elementwise
- returns: `float | Tensor`
- example: `math.erfc(0.5)`

## `math.gamma(x) -> float | Tensor`

Gamma function Γ(x).

- domain: finite real x, not a nonpositive integer; result must stay finite
- shape: elementwise
- returns: `float | Tensor`
- example: `math.gamma(4.5)`

## `math.lgamma(x) -> float | Tensor`

Natural log of |Γ(x)|.

- domain: finite real x, not a nonpositive integer
- shape: elementwise
- returns: `float | Tensor`
- example: `math.lgamma(4.5)`

## `math.log(x, base?) -> float | Tensor`

Natural logarithm, or the base-`base` logarithm with two arguments.

- domain: x &gt; 0; base &gt; 0 and base != 1 when given
- shape: elementwise
- returns: `float | Tensor`
- example: `math.log(81.0, 3.0)`

# binary

## `math.atan2(y, x) -> float | Tensor`

Arc tangent of y/x using both signs to pick the quadrant.

- domain: finite reals (signed zeros respected)
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.atan2(0.75, -0.25)`

## `math.hypot(x, y) -> float | Tensor`

Euclidean norm sqrt(x² + y²) without intermediate overflow.

- domain: finite reals; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.hypot(3.0, 4.0)`

## `math.copysign(magnitude, sign) -> float | Tensor`

Magnitude of the first argument with the sign of the second.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.copysign(3.0, -0.0)`

## `math.pow(base, exponent) -> float | Tensor`

base raised to exponent (float power).

- domain: finite reals; negative base needs an integral exponent; result must stay finite
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.pow(2.0, 10.5)`

## `math.fmod(x, y) -> float | Tensor`

C-style remainder with the sign of x.

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.fmod(-7.5, 2.0)`

## `math.remainder(x, y) -> float | Tensor`

IEEE 754 remainder (nearest-multiple, ties to even).

- domain: finite reals, y != 0
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.remainder(7.0, 2.0)`

## `math.nextafter(x, toward) -> float | Tensor`

Next representable f64 after x toward the second argument.

- domain: finite reals
- shape: elementwise (binary broadcast)
- returns: `float | Tensor`
- example: `math.nextafter(1.0, 2.0)`

# integer

## `math.factorial(n) -> int`

n! with checked i64 overflow.

- domain: int 0 &lt;= n &lt;= 20 (i64 result)
- shape: scalar
- returns: `int`
- example: `math.factorial(12)`

## `math.comb(n, k) -> int`

Binomial coefficient C(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.comb(10, 3)`

## `math.perm(n, k?) -> int`

Partial permutations P(n, k) with checked i64 overflow.

- domain: ints n &gt;= 0, k &gt;= 0 (k defaults to n; 0 when k &gt; n)
- shape: scalar
- returns: `int`
- example: `math.perm(10, 3)`

## `math.gcd(values...) -> int`

Greatest common divisor of the arguments.

- domain: any i64 ints (absolute values; 0 with no arguments)
- shape: scalar
- returns: `int`
- example: `math.gcd(12, 18, 30)`

## `math.lcm(values...) -> int`

Least common multiple of the arguments with checked i64 overflow.

- domain: any i64 ints (0 if any argument is 0); checked overflow
- shape: scalar
- returns: `int`
- example: `math.lcm(4, 6)`

## `math.isqrt(n) -> int`

Integer square root: floor of the exact square root.

- domain: int n &gt;= 0
- shape: scalar
- returns: `int`
- example: `math.isqrt(17)`

# rounding

## `math.floor(x) -> int | Tensor`

Largest integer &lt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.floor(2.75)`

## `math.ceil(x) -> int | Tensor`

Smallest integer &gt;= x.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.ceil(2.25)`

## `math.trunc(x) -> int | Tensor`

Integer part of x (toward zero).

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.trunc(-2.75)`

## `math.round(x) -> int | Tensor`

Nearest integer, ties to even.

- domain: finite scalar (exact for int/rational; i64-checked result) or tensor (stays f64)
- shape: elementwise
- returns: `int | Tensor`
- example: `math.round(2.5)`

# tensor

## `math.tensor(data) -> Tensor`

Build a Tensor from nested numeric data.

- domain: nested numeric lists/tuples with a consistent shape, or a scalar (rank 0); bounded rank/elements
- shape: constructor
- returns: `Tensor`
- example: `math.tensor([1.0, 2.0])`

## `math.matmul(a, b) -> Tensor`

Matrix product (or matrix·vector), shape-checked.

- domain: 2-D shapes (m,k)·(k,n), or matrix·vector; typed ShapeError otherwise
- shape: contraction
- returns: `Tensor`
- example: `math.matmul(math.eye(2), math.ones([2, 2]))`

## `math.dot(a, b) -> float`

Dot product of two vectors.

- domain: two equal-length 1-D vectors (bounded reduction work)
- shape: reduction
- returns: `float`
- example: `math.dot(math.tensor([1.0, 2.0]), math.tensor([3.0, 4.0]))`

## `math.zeros(shape) -> Tensor`

Tensor of zeros with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.zeros([2, 3])`

## `math.ones(shape) -> Tensor`

Tensor of ones with the given shape.

- domain: nonnegative exact int or list/tuple of them (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.ones(3)`

## `math.eye(n) -> Tensor`

n×n identity matrix.

- domain: one nonnegative exact int dimension (bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.eye(2)`

## `math.arange(stop) -> Tensor`

1-D tensor of 0.0..stop-1.

- domain: exact integer stop (negative yields an empty tensor; bounded elements)
- shape: constructor
- returns: `Tensor`
- example: `math.arange(4)`

# reduction

## `math.mean(values) -> int | rational | float`

Mean; exact rational for exact inputs, float once any float enters.

- domain: non-empty iterable of finite numbers
- shape: reduction
- returns: `int | rational | float`
- example: `math.mean([1.0, 2.0, 4.0])`

## `math.sum(values, start?) -> int | rational | float`

Sum; exact for exact inputs, float once any float enters.

- domain: iterable of finite numbers, plus an optional start value
- shape: reduction
- returns: `int | rational | float`
- keywords: `start`
- example: `math.sum([1, 2, 3], start=4)`

# constant

## `math.pi: float`

The circle constant π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.pi`

## `math.e: float`

Euler's number e.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.e`

## `math.tau: float`

The circle constant τ = 2π.

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.tau`

## `math.inf: float`

Positive infinity (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.inf`

## `math.nan: float`

Quiet NaN (f64).

- domain: attribute read; not callable
- shape: scalar
- returns: `float`
- example: `math.nan`



# `order`

Reusable ordering vocabulary (§3.9).

`Ord` is built on the supertrait `Eq`. A conforming type supplies a single
required method — `compare` — and inherits every other operation as a *default
method*: `less`, `eq`, `max2`, and `clamp` are written once here and grafted
onto every type that conforms, with the type's own definition winning if it
provides one. `maximum` is a *bounded generic*: it works for any `T` that is
`Ord`, using only the trait's surface.

# `trait Eq`

Equality by value.

# `trait Ord`

A total order. Supply `compare`; the rest is provided for free.

# `def maximum`

```sema
def maximum[T: Ord](xs: list[T]) -> T !{}
```

**Parameters**

| name | type |
|---|---|
| `xs` | `list[T]` |

**Returns** `T`

**Effects** `!{}`



# `plugins`

Trait objects (§3.9) — open-world polymorphism.

A `Renderer` trait with several unrelated concrete implementations, held
together in one `list[Renderer]` and dispatched dynamically. This is the pattern
classes use *inheritance* for (a heterogeneous collection behind an interface),
done with traits + dynamic dispatch instead — third parties can add new
`Renderer`s without touching a central `enum`. `is` recovers the concrete type
when open-world code needs it.

# `trait Renderer`

Anything that can render itself to a line of text.

# `struct Text`

**Fields**

| field | type | descriptor |
|---|---|---|
| `body` | `str` |  |

# `struct Bullet`

**Fields**

| field | type | descriptor |
|---|---|---|
| `item` | `str` |  |

# `struct Rule`

**Fields**

| field | type | descriptor |
|---|---|---|
| `width` | `int` |  |

# `def render_all`

```sema
def render_all(items: list[Renderer]) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[Renderer]` |

**Returns** `str`

**Effects** `!{}`

# `def count_rules`

```sema
def count_rules(items: list[Renderer]) -> int !{}
```

**Parameters**

| name | type |
|---|---|
| `items` | `list[Renderer]` |

**Returns** `int`

**Effects** `!{}`


