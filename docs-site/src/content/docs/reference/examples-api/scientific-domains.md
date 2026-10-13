---
title: "scientific-domains"
description: "Native scientific domains. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 44
---

> Native scientific domains. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-scientific-domains**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/scientific-domains/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/scientific-domains/src/main.sema), lines 1–80 of 328. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Public scalar scientific domains with explicit, checked semantics.

These values are native Sema domains rather than opaque Python handles. Their
operations therefore have the same typed failures, tagged interchange, and
tree-walker/VM behavior as the rest of the language.
"""

import math
import latex

assure silver

equation kinetic_energy(m: any, v: any) -> any:
    return 1 / 2 * m * v^2

equation bounded_number_theory() -> any:
    return (factorint(360), next_prime(100), prev_prime(100), divisor_count(360))

equation bounded_prime_sequence() -> any:
    return (prime_nth(25), prime(1), prime_count(100), primepi(541))

equation bounded_category_type() -> any:
    category := [2, [0, 1, 0], [0, 1, 1], [0, 1], [[0, -1, -1], [-1, 1, 2], [2, -1, -1]]]
    return (category_validate(category), category_compose(category, 1, 2), category_hom(category, 0, 1), category_isomorphisms(category), functor_validate(category, category, [0, 1], [0, 1, 2]), natural_transformation_validate(category, category, [0, 1], [0, 1, 2], [0, 1], [0, 1, 2], [0, 1]), stlc_type(["lam", "Nat", ["var", 0]], []), stlc_normalize(["app", ["lam", "Nat", ["var", 0]], ["nat", 7]], 1), stlc_definitional_equal(["app", ["lam", "Nat", ["var", 0]], ["nat", 7]], ["nat", 7], 1), category_validate([1, [0], [0], [0], [[-1]]]))

equation bounded_morphism_composition() -> any:
    # `∘` composes functions right-to-left: (f ∘ g)(x) = f(g(x)), so the right
    # operand runs first. It builds a value rather than applying anything, so a
    # composite can be named and reused like any other function.
    double(x) := 2 * x
    shift(x) := x + 3
    forward := double ∘ shift
    backward := shift ∘ double
    # `∘` is left-associative and composition is associative, so both groupings
    # of one chain agree. Either operand may be a native unary kernel: `sqrt`
    # composes exactly like a user-defined equation.
    left_grouped := (sqrt ∘ double) ∘ shift
    right_grouped := sqrt ∘ (double ∘ shift)
    return (forward(5), backward(5), left_grouped(5), right_grouped(5))

equation bounded_constraints() -> any:
    domains := [[0, 1, 2], [0, 1, 2]]
    relations := [[[0, 1], [[0, 2], [1, 1], [2, 0]]]]
    return (csp(domains, relations, 8), solve_constraints(domains, relations, 8), sat(domains, relations), sat([[0, 1]], [[[0], []]]))

def bounded_units():
    energy = Quantity(2.0, "N") * Quantity(3.0, "m")
    bounds = quantity_uncertainty(Quantity(10.0, "m"), Quantity(0.1, "m"))
    return (dimension(energy), dimension_check(energy, "J"), dimension_check("J", "N*m"), simplify_unit(physical_constant("c_light")), unit_prefix("k"), physical_constant("c_light").value_in("m*s^-1"), bounds[0].value_in("m"), bounds[1].value_in("m"), len(base_units()), len(derived_units()))

equation bounded_interpolation() -> any:
    return (interpolate([0, 1, 2], [1, 3, 7], 1 / 2), polynomial_interpolate([0, 1, 2], [1, 3, 7]), polynomial_interpolate([0, 1, 2], [1, 2, 3]))

equation bounded_interpolation_real(xs: any, ys: any, x: any) -> any:
    return (interpolate(xs, ys, x), polynomial_interpolate(xs, ys))

equation bounded_statistics() -> any:
    return (mean([1, 2, 3]), variance([1, 2, 3]), correlation([1, 2, 3], [2, 4, 6]), entropy([0.25, 0.75]), js_divergence([0.25, 0.75], [0.5, 0.5]))

equation bounded_convolution() -> any:
    return convolve([1, 2, 3], [4, 5])

equation bounded_cross_correlation() -> any:
    return correlate([1, 2, 3], [4, 5])

equation bounded_normal() -> any:
    return (normal_pdf(0, 0, 1), normal_logpdf(0, 0, 1), normal_cdf(0, 0, 1), normal_sf(0, 0, 1), normal_logcdf(0, 0, 1), normal_logsf(0, 0, 1))

equation bounded_normal_tails() -> any:
    return (normal_cdf(9, 0, 1), normal_sf(9, 0, 1), normal_logcdf(-40, 0, 1), normal_logsf(40, 0, 1))

equation bounded_normal_quantiles() -> any:
    return (normal_ppf(0.5, 0, 1), normal_ppf(0.975, 1, 2), normal_logppf(-0.6931471805599453, 0, 1), normal_logppf(-800, 0, 1))

equation bounded_rounding(values: any, matrix: any) -> any:
    return (floor(7 / 2), ceil(0 - 7 / 2), round([3 / 2, 5 / 2, 0 - 5 / 2]), trunc((0 - 7 / 2, 7 / 2)), fract([7 / 2, 0 - 7 / 2]), floor(values), round(matrix), floor("x"), subst(fract("x"), "x", 0 - 7 / 2))

equation bounded_svd() -> any:
    return (svd([[3.0, 0.0], [0.0, 2.0], [0.0, 0.0]]), rank([[1e-200, 0.0], [0.0, 5e-201]]))

```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/scientific-domains) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `main`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
