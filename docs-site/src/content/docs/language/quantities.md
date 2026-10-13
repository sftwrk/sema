---
title: Quantities & Units
description: Native units of measure — prefixed SI literals like 2.5nm and 5mM, dimension-checked arithmetic, Quantity[m^2/s] types, CODATA constants, and the explicit equation boundary.
---

Physical values carry their units in Sema. A number glued to a unit is a
**quantity literal**, arithmetic is checked dimension by dimension, and a
signature can demand a dimension. The normative text is
[LANGUAGE.md §5.55](/reference/language-spec/05-construct-catalog/); the decision
records are D154–D158.

**Complete executable program — `language-quantities-1`.** Finite inputs and hard assertions are supplied by the named fixture. [Complete fixture files and assertions](https://github.com/Xpitfire/sema/blob/main/docs-site/snippets/fixtures.json).

```sema
import math
from std.units import kT, celsius

def diffusion_length(d: Quantity[m^2/s], t: Quantity[s]) -> Quantity[m] !{}:
    return math.sqrt(2.0 * d * t)

def main() -> list[any] !{}:
    d = Quantity(2.16e-10, "m^2/s")          # compound unit: a unit expression
    reach = diffusion_length(d, 1ms)          # 6.57e-7 m
    k_on = Quantity(1e8, "M^-1*s^-1")
    rate = k_on * 5uM                         # 500 1/s
    ensure abs(reach.value_in("um") - 0.657267069) < 0.000001
    ensure abs(rate.value_in("1/s") - 500.0) < 0.000001
    ensure abs(celsius(37.0).value_in("K") - 310.15) < 0.000001
    ensure abs((2.5nm + 3Å).value_in("nm") - 2.8) < 0.000001
    ensure kT(310K).value_in("J") > 0.0
    return [reach.to("um"), rate, kT(310K), celsius(37.0), -70mV, 2.5nm + 3Å]
```

## Literals

A unit immediately after a number (no space) makes one token: `250ms`,
`2.5nm`, `310K`, `5mM`, `1.2kDa`, `30pS`, `1e-10m`, `3µM`, `1.5Å`, `10kΩ`. One
symbol per literal, optionally with a glued integer power: `2m^2`, `1s^-1`.
`-70mV` is unary minus on `70mV`. Compound units are arithmetic on literals
(`9.81m / 1s^2`) or a unit expression at a boundary.

## Units and prefixes

| Group | Symbols |
|---|---|
| SI base | `m` `g` (so `kg`) `s` `A` `K` `mol` `cd` |
| SI derived | `rad` `Hz` `N` `Pa` `J` `W` `C` `V` `F` `ohm`/`Ω` `S` `Wb` `T` `H` |
| Accepted | `L` (litre) `M` (molar = mol/L) `Da` `eV` `cal` `bar` — prefixable |
| Unprefixable | `min` `h` `day` `angstrom`/`Å` `atm` |
| Prefixes | `q r y z a f p n u/µ/μ m c d da h k M G T P E Z Y R Q` |

**Disambiguation** is two fixed steps: the *exact symbol wins* (`m` metre,
`M` molar, `min` minute, `mol` mole, `cd` candela, `Pa` pascal, `h` hour, `T`
tesla), *otherwise exactly one prefix + one unit* (`mM` millimolar, `Mm`
megametre, `ms` millisecond, `mS` millisiemens, `kDa`, `µM`). Matching is
case-sensitive and no spelling has two readings.

**Temperature is kelvin.** Celsius is an affine scale (zero is not zero), so it
is never a unit: `celsius(37.0)` is `310.15 K` and `t.to_celsius()` reads one
back. `37degC` is a lex error pointing at `celsius`.

## Unit expressions

`Quantity(value, "unit")`, `q.to("unit")`, `q.value_in("unit")`, and the
`Quantity[...]` type take a unit expression: factors joined by `*`, `·`, a
space, or `/`, each with an optional `^int`, plus parentheses —
`"m^2/s"`, `"M^-1*s^-1"`, `"J/(mol*K)"`, `"kg m^2 / s^2"`. `/` divides by the
next factor only (`J/mol/K` = `J/(mol*K)`).

## Arithmetic

| Expression | Result |
|---|---|
| `1.5s + 250ms` | `1.75 s` (left operand's unit) |
| `2s + 3nm` | `DimensionError: cannot add length (m) to time (s)` |
| `2 + 1s` | `DimensionError` — a plain number has no dimension |
| `2 * 1s`, `1s / 4` | `2 s`, `0.25 s` |
| `9.81m / 1s^2` | `9.81 m/s^2` |
| `90s / 1.5s` | `60.0` — dimensionless results are plain floats |
| `(4m^2) ** 0.5`, `math.sqrt(4m^2)` | `2 m` (exponents must stay integral) |
| `math.exp(2nm)` | `DimensionError` — write `math.exp(x / 1nm)` |
| `sum([1s, 250ms])`, `max([1nm, 2Å])` | `1.25 s`, `1 nm` |

## Conversion and printing

`q.to("um")` is the same quantity expressed in `um`; `q.value_in("um")` is its
magnitude (a float); `q.value_si` is the SI magnitude and `q.unit` the display
unit. Literals print in the unit they were written in; products print in a
coherent SI spelling (`J/(K*mol)`, `m^2/s`, `1/s`). JSON uses
`{"$sema.type":"quantity","$sema.value":{"value":2.5,"unit":"nm"}}` and round
trips exactly.

## Dimension types

`Quantity[<unit expression>]` is a quantity of that dimension; the scale does
not matter (`Quantity[nm]` is `Quantity[m]`), `Quantity[1]` is `float`, plain
`Quantity` is any dimension, and `duration` is `Quantity[s]`. `sema check`
reports mismatches where both sides are known, with the span; at run time every
annotated parameter, return, and field is checked:

**Non-runnable sketch.** Illustrative diagnostic output, not input source or a promise of byte-for-byte CLI formatting.

```text
DimensionError: argument 'd' for diffusion_length() has the wrong dimension:
expected Quantity[m^2/s] — diffusivity (m^2/s), got length (m) (2 nm)
```

## Constants

`from std.units import ...` — CODATA 2018 values as typed quantities:
`c_light`, `h_planck`, `hbar`, `e_charge`, `k_B`, `N_A`, `R`, `F_faraday`,
`epsilon_0`, `mu_0`, `G_newton`, `m_e`, `m_p`, `m_u`, `g_n`; plus `kT(T)` and
`celsius(degrees)`. `physical_constant("k_B")` reads the same table.

## Equations take plain numbers

An `equation` (and `ode`, `solve`, every equation-engine builtin) computes on
dimensionless numbers. A quantity argument is a `DimensionError` naming the
fix — pass `x.value_in("nm")` and rebuild the answer with `Quantity(y, "nm")` —
so the unit of every magnitude is visible at the boundary.
