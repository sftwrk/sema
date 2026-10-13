---
title: "proof-polynomial"
description: "Native polynomial proof. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 40
---

> Native polynomial proof. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

This project has no separate README; the profile prerequisites below and canonical manifest are authoritative.

## Profiles and prerequisites

- **native-polynomial-proof**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{}`.

## Source preview

Named real-context fragment: [`examples/proof-polynomial/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/proof-polynomial/src/main.sema), lines 1–43 of 43. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
"""Exact, checked polynomial identities without pretending Sema is Lean.

`prove_identity(lhs, rhs)` reads the equation syntax directly, normalizes only
the bounded integer-polynomial fragment, and independently replays the emitted
certificate. Unsupported/domain-sensitive claims stay `unknown`; false claims
carry a concrete checked counterexample.
"""

assure silver

equation binomial_cube() -> ProofResult:
    return prove_identity(
        ("x" + "y")^3,
        "x"^3 + 3*"x"^2*"y" + 3*"x"*"y"^2 + "y"^3,
    )

equation false_square() -> ProofResult:
    return prove_identity("x"^2, "x")

equation domain_sensitive() -> ProofResult:
    return prove_identity("x" / "x", 1)

test "checked polynomial proof outcomes remain distinct":
    check binomial_cube().status == "proved"
    check binomial_cube().accepted
    check false_square().status == "disproved"
    check domain_sensitive().status == "unknown"

def main() !{observe.record}:
    proved = binomial_cube()
    disproved = false_square()
    unknown = domain_sensitive()
    ensure proved.status == "proved" and proved.accepted
    ensure disproved.status == "disproved"
    ensure unknown.status == "unknown"
    log.info(
        "polynomial proof",
        proof_ref=proved.proof_ref,
        certificate=proved.certificate,
        counterexample=disproved.counterexample,
        unknown_reason=unknown.reason,
    )
    return proved.proof_ref
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/proof-polynomial) contains 1 admitted source files and 0 admitted data files. No source or data is silently treated as optional.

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
