# Lean theorems

Six theorem declarations exercise the supported Int/Nat arithmetic fragment:
successor bounds, signed floor-division/remainder reconstruction, Nat
non-negativity, half-open ranges, integer positivity and a closed product.
Neither elaboration nor concrete runtime examples prove universal truth.

## Ordinary hermetic execution

```sh
target/debug/sema check examples/lean-theorems
SEMA_STRICT=1 target/debug/sema run examples/lean-theorems -- --profile hermetic
```

`check` elaborates the six declarations without launching Lean. The default
`hermetic` runtime profile executes 31 concrete cases and returns six claim
groups, the holding count, signed quotients/remainders and empty/half-open
ranges. Those arithmetic observations are computed once and are the same
values used by the corresponding regression predicates, not an independent
copy of the computations. The receipt reports `kernel_status="not-invoked"`
and `verified=false`. This ordinary run does not require a Lean installation.

## Managed-formal development and whole-project Gold

Put the genuine Lean **4.10.0** toolchain's `bin` directory first on `PATH`.
Canonical CI already provisions that version. For example, with the standard
elan installation:

```sh
export PATH="$HOME/.elan/toolchains/leanprover--lean4---v4.10.0/bin:$PATH"
SEMA_STRICT=1 target/debug/sema run examples/lean-theorems -- --profile development
SEMA_STRICT=1 target/debug/sema assure examples/lean-theorems --grade gold
```

The development consumer submits the six exact supported translations to
`lean.check` and exposes `declarations_checked=6`. Its permanent consumer test
requires genuine clean kernel/process evidence, the exact version, actual
kernel path/digest and the submitted source digest. It also requires the same
kernel to reject the false proposition that every integer is less than itself.
Missing or wrong Lean is a failure, not a skipped test or substituted process.
The source digest binds evidence to the source submitted to Lean; it is not a
hash assertion over regression seeds or an exemption from mutation testing.

Whole-project tests and Gold assurance execute this development consumer in
addition to the ordinary hermetic receipt tests, including the default
`main()` assertion. Thus **whole-project Gold is a managed-formal assurance
lane requiring real Lean processes**, not a hermetic/no-process lane. The
module and project retain Gold scope; no theorem, concrete case, mutation
threshold or private target is removed. These commands describe required
verification, not a recorded successful result.

A successful development kernel check is still `CheckedUntrusted` with
`accepted=false` and `verified=false`. Provenance verification, execution
confinement, origin authentication and certificate replay remain false. The
false theorem has `Unknown` / `lean-rejected-source`, a nonzero check exit and
no successful kernel-check claim. These are genuine development observations,
not production `Verified` evidence.

Production acceptance separately requires an immutable root-owned pinned
toolchain, deny-by-default execution confinement and independent proof replay;
those prerequisites remain unavailable here. No profile clears production
pins, falls back from production to PATH or substitutes an imitation Lean
process. This example makes no Mathlib, nonlinear, universal scientific or ML
proof claim.
