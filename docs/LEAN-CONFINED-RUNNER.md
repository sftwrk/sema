# Lean Confined Runner — Disabled Prototype and Qualification Contract

Status: **prototype implemented, public execution disabled**, 2026-07-13.
Owning code: `crates/sema-runtime/src/lean.rs`,
`crates/sema-runtime/src/lean/runner.rs`, and
`crates/sema-runtime/src/sandbox.rs`. Language contract: LANGUAGE.md D109.

## 1. Public behavior

`runner::available()` is deliberately `false`. A validated explicit Lean pin
therefore returns `Unavailable` before any process launch on every platform.
The public adapter cannot produce `AuthenticatedConfined` or `Verified`.
Development PATH checks may execute under the ordinary bounded process path,
but return only `CheckedUntrusted`.

Toolchain selection at interpreter construction is I/O-free. `lean.check`
validates type/arity/source size and the named-theorem fragment first, requests
a source/pin/policy-bound discovery approval, and only then resolves and hashes
the selected executable. A second exact execution approval binds the resolved
identity; the kernel is revalidated after approval and before any temporary
directory or child process is created.

Every public result has:

- `accepted = false`;
- `execution_confined = false`;
- `origin_authenticated = false`;
- `certificate_replayed = false`; and
- `lean.is_verified(result) = false`.

`lean.is_verified` additionally requires an origin-registered result with
`Verified` status, clean kernel/process evidence, authenticated provenance,
confinement, certificate replay, and a non-empty certificate. No current code
constructs such a result.

## 2. What the prototype exercises

The macOS-only prototype validates the direct `/usr/bin/sandbox-exec`
launcher, a digest-pinned root-owned/non-writable Lean 4.10.0 toolchain, a
private `0700` work directory, and bounded source/output/wall time. It clears
the environment, denies network and most writes, and revalidates the toolchain
around both child invocations. The work directory contains no source file:
Sema writes the exact bounded source bytes once to the child stdin pipe and
Lean opens `/dev/fd/0`, removing the former same-UID pathname swap/restore
race. The deterministic 32-field `sema.lean-certificate/v2` record binds that
transport and replay rejects every field corruption.

The candidate proof fragment is `sema.lean-fragment/v3`: one or more named,
top-level, single-line `theorem` declarations only. Lean 4.10 elaborates
`example` under `withoutModifyingEnv`, so examples do not persist as proof
roots in `.olean` artifacts and are rejected before launcher lookup. Ordinary
untrusted example checking must use a future, separately named API rather than
weakening the qualifying proof policy.

These mechanics are test evidence for a future runner, not production
confinement evidence. A spawn failure carries no confinement attestation, and
the prototype is unreachable from `lean.check` for pinned kernels.

## 3. Why it remains disabled

All of these are release blockers:

1. **Allow-default authority.** The Seatbelt profile is allow-default for host
   reads, process creation, and Mach/IPC. Denying network and writes does not
   make untrusted tactics, macros, or elaborators isolated.
2. **Missing resource quotas.** Wall-time and output caps do not bound memory,
   CPU, child processes, descriptors, or scratch consumption.
3. **Incomplete toolchain identity.** The selected executable is digest-bound
   and the toolchain tree is ownership/mode checked, but all `.olean` files,
   libraries, loader dependencies, and auxiliary checker/auditor binaries are
   not yet bound by one immutable content manifest.
4. **Metadata replay is not theorem replay.** `replay_verify` re-derives bounded
   metadata and hashes; it does not independently invoke Lean's kernel over a
   proof artifact or validate an `.olean` with `lean4checker --fresh`.
5. **No transitive axiom audit.** The certificate's `axioms_allowed=false`
   field is declarative. A qualifying auditor must traverse every submitted
   root's type/value closure and each encountered axiom's type under explicit
   work bounds; parsing `#print axioms` output is not an acceptable boundary.
6. **Unsigned local attestation.** The certificate is useful for corruption
   tests inside one process, but is not an independently authenticated
   execution record.
7. **Platform qualification is absent.** There is no equivalent isolated
   worker and hostile-input matrix for Linux and Windows.

## 4. Qualification gate

`runner::available()` may become conditional only after one implementation
and independent review prove all of the following:

- deny-default filesystem/process/IPC/network policy or a separate-UID/
  container worker with an explicit allowlist;
- enforced memory, CPU, process, descriptor, scratch, wall, input, and output
  quotas;
- retain the landed race-free bounded-pipe binding between submitted bytes and
  the bytes opened by Lean;
- exact binary/toolchain provenance and immutable dependency closure;
- sealed `.olean` production with exact named proof roots;
- fresh same-kernel replay through an independently launched, digest-pinned
  Lean 4.10 `lean4checker --fresh` plus a separate bounded transitive-axiom
  auditor;
- authenticated, replayable evidence whose consumer checks every claim;
- hostile tactic/macro/IO tests plus macOS, Linux, and Windows qualification;
- source-current security inventory and release-gate evidence.

Lean's official trust guidance does not classify `lean4checker` as an
implementation-independent verifier: it reuses Lean's kernel and trusts the
`.olean` decoder's structural validity. A successful future 4.10 pipeline can
therefore justify only an explicitly named `KernelReplayed` + `AxiomAudited`
tier (or remain `CheckedUntrusted`), not broad `Verified`. Production
`Verified` requires a qualified exporter/comparator/external-checker pipeline.
The official comparator does not support Lean 4.10, so that claim requires a
qualified Lean upgrade or a separately reviewed security-sensitive backport.
The pinned tool/checker/auditor inputs and hostile qualification matrix are in
[`research/13-lean-proof-supply.md`](./research/13-lean-proof-supply.md).

Until then, documentation, registry metadata, and tests must describe the
prototype as unavailable rather than `AuthenticatedConfined`.

## 5. Current evidence

- `cargo test -p sema-runtime --lib 'lean::' --locked --offline --
  --test-threads=1`: 31 declared unit/prototype tests are green; 30 exercised
  locally and the operator-provisioned root-owned-toolchain test reported its
  explicit self-skip. The real local Lean 4.10 + Seatbelt stdin-pipe test did
  execute.
- `cargo test -p sema-runtime --lib process_limits::tests --locked --offline`:
  12/12 bounded-child tests pass, including exact stdin delivery, blocked-write
  deadline, memory/process-group, output, and descendant cleanup probes.
- `cargo test -p sema-runtime --test lean_adapter --locked --offline`: 6/6
  public tree/VM adapter tests pass.
- `cargo test -p sema-cli --test governance --locked --offline`: 39/39 pass,
  including denial-before-resolution and source-redacted discovery binding.
- Parallel adapter tests use process-unique project directories so concurrent
  Cargo invocations cannot overwrite each other's generated Sema source.

These tests establish the fail-closed public boundary and prototype mechanics;
they do not qualify production Lean execution.
