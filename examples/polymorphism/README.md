# polymorphism — traits, default methods, supertraits, bounded generics

A small, **runnable** example (deterministic; no model calls) that exercises
Sema's polymorphism model (§3.9). Sema has no classes or implementation
inheritance; reuse comes from **traits with default methods** + **composition**,
polymorphism comes from **traits** (ad-hoc) and **generics** (parametric).

```
sema run examples/polymorphism
# latest=2.0 dearest=1799 cheaper=[1299, 999] top=high clamped=2.0 rendered=Report|----|- alpha|- beta rules=1
sema assure examples/polymorphism --grade gold
# 9/9 tests, 5/5 generated properties, 33/38 mutants killed (87%)
```

## What it shows

| Feature | Where |
| --- | --- |
| Trait with a **supertrait** | `order.sema` — `trait Ord (Eq)` |
| **Default (provided) methods** derived from one required method | `order.sema` — `less`/`eq`/`max2`/`clamp` from `compare` |
| **Bounded generic** reused across types | `order.sema` — `maximum[T: Ord](xs: list[T])` |
| Struct conforming via the **header list** | `main.sema` — `struct Version (Ord)` |
| Struct conforming **out of line** (retrofit) | `main.sema` — `impl Ord for Money` |
| **Enum** conforming to the same trait | `main.sema` — `enum Severity (Ord)` |
| Own method **overrides** a default | (see `tests/traits.rs`) |
| **Trait objects** — heterogeneous `list[Renderer]` dispatched dynamically | `plugins.sema` — `render_all(items: list[Renderer])` |
| **`is`** narrowing / conformance test | `plugins.sema` — `1 if it is Rule else 0` |
| **Conditional expressions** in default bodies | `then if cond else else_` |
| Functional style: immutable data + comprehension | `main.sema` — `[p.minor_units for p in prices if p.less(dearest)]` |
| Gold assurance without unsupported trait-law instantiation | `main.sema` — fixed boundary tests + concrete wrapper properties |

## The idea

A conforming type supplies **only `compare`**. Everything else — `less`, `eq`,
`max2`, `clamp` — is written once in the trait as a default method and grafted
onto every conformer, the type's own definition winning if it provides one. The
supertrait `Eq`'s obligation (`eq`) flows down through `Ord` and is satisfied by
`Ord`'s default. `sema check` enforces the contract: a type that lists `(Ord)`
but never defines `compare` is a hard error (see `tests/traits.rs`).

This is the modern answer to "I want inheritance": shared behavior through
default methods and composition, without a class hierarchy.
