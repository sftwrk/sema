# Lean 4.10 Proof Supply and Replay Contract

Status: implementation research, 2026-07-13. This document narrows the
production contract; it does not qualify the current disabled runner.

## Verdict

Lean 4.10 can support four distinct phases:

1. confined named-theorem elaboration;
2. sealed `.olean` production;
3. fresh same-kernel replay with pinned `lean4checker`;
4. a separate bounded transitive-axiom audit.

Those phases do **not** establish implementation-independent verification.
Lean's official guidance describes `lean4checker` as replay through Lean's own
kernel while still trusting structural `.olean` decoding. Sema must expose an
honest `KernelReplayed` + `AxiomAudited` tier, or retain `CheckedUntrusted`.
Broad `Verified` remains reserved for a qualified exporter/comparator/external
checker pipeline.

The official comparator does not support Lean 4.10. Its earliest repository
history already targets Lean 4.20 release candidates. Production must either:

- remain on 4.10 and stop at the explicitly named same-kernel tier; or
- upgrade Lean and qualify comparator, exporter, external checker, sandbox,
  and supply chain as one immutable bundle.

A comparator backport to 4.10 would be a security-sensitive fork, not a normal
dependency pin.

## Persisted proof roots

The qualifying fragment accepts named `theorem` declarations only. Lean 4.10
elaborates `example` under `withoutModifyingEnv`, so the declaration is absent
from the resulting module and cannot be a replay root. Rewriting examples is
permitted only in a future explicitly specified transform that binds both the
original and transformed bytes plus deterministic generated names.

Source: Lean 4.10 [`MutualDef.lean`](https://github.com/leanprover/lean4/blob/v4.10.0/src/Lean/Elab/MutualDef.lean#L889-L896).

## Phase 1: hermetic artifact production

Artifact production should use Lean's `--stdin` mode, which gives the module
the deterministic name `_stdin` and supports `-o`:

```sh
env -i \
  LEAN_SYSROOT=/opt/lean-4.10.0 \
  LEAN_PATH=/job/out \
  /opt/lean-4.10.0/bin/lean \
  --stdin \
  -o /job/out/_stdin.olean \
  -t 0 \
  -j 1 \
  -M <memory_mb> \
  -T <heartbeat_limit> \
  -DwarningAsError=true
```

Lean-side `-M` and `-T` bounds complement, but do not replace, OS-enforced CPU,
wall, memory, process, descriptor, scratch, input, artifact, and output quotas.
The worker must invoke absolute paths under an empty environment and exact
`LEAN_SYSROOT`/`LEAN_PATH`; no inherited search path or plugin variable is
allowed. See Lean 4.10 [`shell.cpp`](https://github.com/leanprover/lean4/blob/v4.10.0/src/util/shell.cpp)
and [`Path.lean`](https://github.com/leanprover/lean4/blob/v4.10.0/src/Lean/Util/Path.lean).

The broker, not the Lean child, admits the artifact. It must open without
following links, enforce a byte ceiling while hashing, publish into a private
immutable namespace, and revalidate identity before and after every consumer.
Different checker/auditor identities receive only a read-only sealed view.
Symlink, hardlink, delete/recreate, directory-entry substitution, and same-UID
swap/restore attempts must fail.

## Phase 2: fresh same-kernel replay

Pin and hermetically source-build `lean4checker` tag `v4.10.0`, commit
`0c3323271991c2dfe75f8be7d21bf93886419736`. Its toolchain is exactly
`leanprover/lean4:v4.10.0` and its package manifest has no dependencies.

```sh
/opt/lean-4.10.0/bin/lake build lean4checker

env -i \
  LEAN_SYSROOT=/opt/lean-4.10.0 \
  LEAN_PATH=/sealed/job \
  /opt/sema-lean-tools/bin/lean4checker \
  --fresh _stdin
```

`--fresh` is mandatory: it replays declarations into a fresh environment.
Running without it can never qualify. Replay success is `kernel_replayed`, not
`externally_verified`, because `Environment.replay` shares Lean's kernel and
skips unsafe/partial constants while admitting axiom declarations.

Primary sources: [`lean4checker` v4.10.0](https://github.com/leanprover/lean4checker/tree/v4.10.0),
its [`Main.lean`](https://github.com/leanprover/lean4checker/blob/v4.10.0/Main.lean),
and Lean [`Replay.lean`](https://github.com/leanprover/lean4/blob/v4.10.0/src/Lean/Replay.lean).

## Phase 3: bounded transitive-axiom audit

A separate reviewed `sema-lean-axiom-audit` executable, built against the same
immutable Lean 4.10 supply, must:

- take submitted roots only from `ModuleData.constNames`;
- require exact module name, expected import closure, and at least one root;
- reject unsafe, partial, absent, and unexpected declaration kinds;
- recursively traverse every root's type and value with a visited set;
- traverse definitions, theorems, opaque values, constructors, recursors, and
  inductive declarations;
- record each `axiomInfo` and also traverse that axiom's type;
- canonically sort and deduplicate roots, names, and closure;
- enforce node/name/depth/work/time/output ceilings; and
- emit bounded canonical JSON and require the configured axiom policy.

Do not parse textual `#print axioms` output. Lean 4.10's collector records an
axiom without traversing the axiom's type, which can miss transitive
dependencies. The auditor needs the reviewed correction from [Lean issue
#8840](https://github.com/leanprover/lean4/issues/8840) and [PR
#8842](https://github.com/leanprover/lean4/pull/8842), commit
`97aca690d0178103b1c82e265657f335ca922bbb`.

## Evidence tiers

Certificates must keep these claims separate:

- `metadata_replayed`: request, policy, hashes, profile, bounds, and process
  results are internally consistent;
- `kernel_replayed`: a fresh confined process replayed the sealed artifact;
- `axiom_audited`: a separate confined auditor computed the complete bounded
  closure and matched policy; and
- `externally_verified`: an implementation-independent checker accepted the
  exported proof.

The current Sema prototype implements only `metadata_replayed`. No producer
status string may derive any stronger claim.

Official trust references: [Validating Lean
Proofs](https://lean-lang.org/doc/reference/latest/ValidatingProofs/), [Lean
Axioms](https://lean-lang.org/doc/reference/latest/Axioms/), and the official
[comparator repository](https://github.com/leanprover/comparator).

## Immutable supply manifest

A qualifying manifest binds at least:

- Lean tag `v4.10.0`, source commit
  `c375e19f6b656fcd594cdca3a38b8578634df8cd`, platform archive digest, and a
  normalized extracted-tree manifest of path/type/mode/size/SHA-256;
- all stdlib `.olean` files, `libLean`, loader/runtime libraries, executables,
  and dynamic dependencies;
- lean4checker source/tree/toolchain/manifest, built binary, and dependencies;
- auditor source/algorithm/binary/dependencies;
- broker, worker, launcher, profile, rootfs/image, and platform identities;
- exact argv/environment for every phase; and
- signer public key/key ID, with signing material inaccessible to every child.

The Lean 4.10 GitHub release does not publish API digests for old assets, so
tag/URL identity is insufficient. Controlled release acquisition must record
the exact archive bytes. See the [Lean 4.10.0
release](https://github.com/leanprover/lean4/releases/tag/v4.10.0).

## Adversarial qualification

The release gate must, at minimum, reject:

- mutation of stdlib `.olean`, `libLean`, or any tool while `bin/lean` stays
  unchanged;
- checker/auditor/toolchain swap between admission and use;
- `_stdin.olean` shadowing through search paths;
- artifact symlink, hardlink, delete/recreate, truncation, corruption,
  oversize, or malformed structure;
- inherited `PATH`, `LEAN_PATH`, `LEAN_SYSROOT`, `LD_PRELOAD`, `DYLD_*`, plugin,
  or locale influence;
- short stdin writes, `EPIPE`, boundary/over-limit source, missing/extra roots,
  hidden imports, and module-name drift;
- replay without `--fresh`, unsafe/partial declarations, zero roots, and
  environment-hacking declarations;
- `sorryAx`, custom axioms, `Classical.choice`, `propext`, `Quot.sound`,
  `Lean.ofReduceBool`, `Lean.trustCompiler`, and `native_decide` outside policy;
- issue-8840-shaped transitive axioms and axioms hidden behind every supported
  declaration kind;
- tactic filesystem/network/process/IPC/environment/dynamic-library access;
- CPU, memory, process, fd, scratch, output, and wall exhaustion or surviving
  descendants; and
- certificate corruption, nonce reuse, cross-job/platform replay, key rotation,
  missing phases, signer exposure, and every supported-platform mismatch.

None of these gates may self-skip in release qualification.
