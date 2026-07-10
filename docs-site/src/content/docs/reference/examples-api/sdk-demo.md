---
title: "sdk-demo"
description: "Embedding Sema via the SDK — driving the runtime from a host program."
sidebar:
  order: 25
---

> Embedding Sema via the SDK — driving the runtime from a host program.

Run it from `sema/`:

```bash
sema check examples/sdk-demo
SEMA_STRICT=1 sema run examples/sdk-demo
sema assure examples/sdk-demo --grade silver
```

## Source

### `src/main.sema`

```sema
# Using the Sema SDK (sdk/sema/ai.sema, vendored here as `ai`). Text runs on the
# built-in/GGUF engine out of the box; vision/OCR/STT/TTS bind small HF models
# via the Python bridge once `sema get-models` + the SDK extras are installed.

from sdk_demo.ai import chat, similarity, ask

def weather(city: str) -> str !{}:
    sem "Get the weather for a city"
    return "sunny in " + city

def main() -> None !{model.invoke, model.embed, ffi.call, observe.record}:
    # Text generation via the configured model (mock by default, real GGUF when
    # sema.toml points [models] generate at a real model — §5.43).
    log.info("chat", reply=chat("Say hello in one word."))
    # Embedding similarity (built-in embedder; a real one swaps in via config).
    log.info("similarity", score=similarity("a red sunset", "a crimson dusk"))
    # Tool-using agent (the SDK's ask() = model + your Sema functions as tools).
    log.info("agent", answer=ask("what is the weather in Berlin?", [weather]))
```

### `src/ai.sema`

```sema
# Sema SDK — the multimodal capability surface, written in Sema.
#
# The language does not ship blank: this module is the "standard AI library".
# Each function is a clean native Sema interface; the backend is chosen by the
# config/model registry (§5.38/§5.43). Text + embeddings run on the built-in /
# GGUF engines out of the box; vision/OCR/STT/TTS reuse small HuggingFace models
# through the Python bridge (§5.44) — we don't reinvent well-solved wheels, we
# bind them behind a Sema interface. Swap any backend in `sema.toml` (D48/D51).

import python
import tools

# ---- text ----------------------------------------------------------------

def chat(prompt: str) -> str !{model.invoke, ffi.call}:
    sem "Generate a natural-language response with the configured text model"
    return tools.run(prompt, []).get("answer")

def ask(question: str, toolset: list) -> str !{model.invoke, ffi.call}:
    sem "Answer a question, letting the model call the given Sema functions as tools"
    return tools.run(question, toolset).get("answer")

# ---- embeddings ----------------------------------------------------------

def embed_text(text: str) -> list[f64] !{model.embed}:
    sem "Embed text into a vector with the configured embedding model"
    return embed(text)

def similarity(a: str, b: str) -> f64 !{model.embed}:
    sem "Cosine similarity of two texts' embeddings"
    return (a ~= b).score

# ---- vision (reuses a small HF caption/vision model) ---------------------

def caption(image_path: str) -> str !{proc.run, fs.read}:
    sem "Describe an image in natural language"
    return python.call("sema_sdk.vision", "caption", [image_path])

def vqa(image_path: str, question: str) -> str !{proc.run, fs.read}:
    sem "Answer a question about an image"
    return python.call("sema_sdk.vision", "vqa", [image_path, question])

# ---- OCR -----------------------------------------------------------------

def ocr(image_path: str) -> str !{proc.run, fs.read}:
    sem "Extract text from an image (OCR)"
    return python.call("sema_sdk.ocr", "read", [image_path])

# ---- speech --------------------------------------------------------------

def transcribe(audio_path: str) -> str !{proc.run, fs.read}:
    sem "Transcribe speech from an audio file to text (STT)"
    return python.call("sema_sdk.stt", "transcribe", [audio_path])

def speak(text: str, out_path: str) -> str !{proc.run, fs.write}:
    sem "Synthesize speech audio from text (TTS); returns the output path"
    return python.call("sema_sdk.tts", "speak", [text, out_path])
```

## Reflected API

# `ai`

# `def chat`

```sema
def chat(prompt: str) -> str !{model.invoke, ffi.call}
```

**Parameters**

| name | type |
|---|---|
| `prompt` | `str` |

**Returns** `str`

**Effects** `!{model.invoke, ffi.call}`

# `def ask`

```sema
def ask(question: str, toolset: list) -> str !{model.invoke, ffi.call}
```

**Parameters**

| name | type |
|---|---|
| `question` | `str` |
| `toolset` | `list` |

**Returns** `str`

**Effects** `!{model.invoke, ffi.call}`

# `def embed_text`

```sema
def embed_text(text: str) -> list[f64] !{model.embed}
```

**Parameters**

| name | type |
|---|---|
| `text` | `str` |

**Returns** `list[f64]`

**Effects** `!{model.embed}`

# `def similarity`

```sema
def similarity(a: str, b: str) -> f64 !{model.embed}
```

**Parameters**

| name | type |
|---|---|
| `a` | `str` |
| `b` | `str` |

**Returns** `f64`

**Effects** `!{model.embed}`

# `def caption`

```sema
def caption(image_path: str) -> str !{proc.run, fs.read}
```

**Parameters**

| name | type |
|---|---|
| `image_path` | `str` |

**Returns** `str`

**Effects** `!{proc.run, fs.read}`

# `def vqa`

```sema
def vqa(image_path: str, question: str) -> str !{proc.run, fs.read}
```

**Parameters**

| name | type |
|---|---|
| `image_path` | `str` |
| `question` | `str` |

**Returns** `str`

**Effects** `!{proc.run, fs.read}`

# `def ocr`

```sema
def ocr(image_path: str) -> str !{proc.run, fs.read}
```

**Parameters**

| name | type |
|---|---|
| `image_path` | `str` |

**Returns** `str`

**Effects** `!{proc.run, fs.read}`

# `def transcribe`

```sema
def transcribe(audio_path: str) -> str !{proc.run, fs.read}
```

**Parameters**

| name | type |
|---|---|
| `audio_path` | `str` |

**Returns** `str`

**Effects** `!{proc.run, fs.read}`

# `def speak`

```sema
def speak(text: str, out_path: str) -> str !{proc.run, fs.write}
```

**Parameters**

| name | type |
|---|---|
| `text` | `str` |
| `out_path` | `str` |

**Returns** `str`

**Effects** `!{proc.run, fs.write}`



# `main`

# `def weather`

```sema
def weather(city: str) -> str !{}
```

**Parameters**

| name | type |
|---|---|
| `city` | `str` |

**Returns** `str`

**Effects** `!{}`

# `def main`

```sema
def main() -> None !{model.invoke, model.embed, ffi.call, observe.record}
```

**Returns** `None`

**Effects** `!{model.invoke, model.embed, ffi.call, observe.record}`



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


