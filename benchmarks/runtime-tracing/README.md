# Sema runtime benchmark lanes

Whole-process benchmarks for the Sema runtime's observation spine. Every lane
records the same identity block (machine, toolchain versions, binary sha256,
build-tree revision + dirty state, workload sha256), interleaves its A/B arms
(order flips every sample), retains exactly 60 measured pairs after three
fixed warmup pairs, and reports medians and nearest-rank p95 for wall time,
CPU, and peak RSS (rusage via `wait4`, page faults as the allocation proxy),
verifies identical-result digests across
arms, and emits a machine-readable JSON record next to the human summary.
Lane schema v2 additionally records one canonical protocol-config fingerprint
(metric protocol, runtime engine, warmups/samples, trace/journal level, reads,
event minima, and required instrumentation), an aggregate workload fingerprint,
host health, and artifact/event/op evidence for every measured pair.
Consolidation requires finite positive raw wall-time samples for both arms,
recomputes their summaries and protocol-specific median/p95 overheads, and
rejects claimed metrics, paired percentages, or paired wall deltas that do not
match those samples.

## Lanes

| lane | script | A vs B |
|---|---|---|
| `event_dense_audit` / `event_dense_standard` | `benchmark.py` | journal `off` vs `audit`/`standard`, 12,000 observation boundaries per run |
| `kernel_dominant_audit` | `lane_runtime.py` + `workloads/kernel` | journal `off` vs `audit`; native matmul-dominated compute, 24 boundaries |
| `kernel_standard_release` | `lane_runtime.py` + `workloads/kernel` | journal `off` vs `standard`; production kernel-dominant release gate |
| `model_seam_audit` | `lane_runtime.py` + `workloads/model-seam` | journal `off` vs `audit`; 250 rounds through the deterministic MockEngine (`semantic.*` = `model.invoke`, `embed` = `model.embed`) |
| `dap_attached` | `lane_dap.py` + `workloads/dap` | plain `sema run` vs the same project executed to completion under a scripted framed DAP session (no breakpoints) |
| `debug_web_serving` | `lane_debug_web.py` + `workload/` | fresh run with `sema debug serve` idle vs the same run while N scripted HTTP reads (healthz/manifest/events pages/sources) hit a served finished run |
| `replay_verification` | `lane_replay.py` | fresh run vs `sema debug replay <project> --against <run-dir>`; records an honest `blocked` result while the verb is absent |
| `nojournal_binary_baseline` | `lane_nojournal.py` + `workloads/kernel` | default release binary with journal `off` vs a same-source release binary built with `sema-runtime/no-journal`; paired raw timings and zero-evidence artifacts are verified for every sample |

## Run everything

```sh
benchmarks/runtime-tracing/run-all.sh # builds both release binaries with the pinned toolchain
benchmarks/runtime-tracing/run-all.sh --skip-build \
  --sema /path/to/release/sema \
  --nojournal-sema /path/to/no-journal/release/sema
```

Pinned toolchain defaults: `/opt/homebrew/bin/cargo`, `RUSTC=/opt/homebrew/bin/rustc`,
`RUSTDOC=/opt/homebrew/bin/rustdoc`, `CARGO_TARGET_DIR=/tmp/sema-target-perflanes`.
The no-journal binary is built from the same build tree into the separate
`${CARGO_TARGET_DIR}-nojournal` directory, preventing one release artifact
from overwriting the other. The ninth lane records both binary hashes, feature
identities, versions, architecture descriptions, the shared source identity,
workload identity, host snapshot, and all interleaved timing pairs.
Consolidated output lands in `results/consolidated.json` + `results/summary.md`;
large raw per-lane logs land under `.sema/raw/<stamp>/` (gitignored).
Each suite replaces stable `results/lane-*.json` files before sampling so a
failed lane cannot inherit stale evidence; timestamped raw logs retain history.
`SEMA_BENCH_BUILD_TREE` names the tree the binary was built from when it is
not this checkout (recorded in each lane's `source` block).

## Active v3 qualification

`run-all-v3.sh` is the active, non-retroactive ten-lane contract. Each top-level
invocation creates a unique `.sema/raw-v3/<attempt>/` and writes all logs and
machine JSON directly beneath it. `results-v3/` is only a staged, replaceable
latest-attempt view; replacing it cannot erase authoritative attempt evidence.
The retained v2 report is copied into the private snapshot and shown as a
nonblocking appendix, never regraded. The exact policy is
`performance-policy-v3.json` (`sha256:d60c66a…`); the repaired reviewed
12-file measurement-producer identity is `e97bf5bf…`.

Before any timing, `host_preflight_v3.py` requires native Darwin arm64, exact
host/toolchain identity, AC power, High Power Mode (both current `powermode 2`
and legacy split-key encodings are understood), nominal thermal and memory
state, at least 90% idle over 60 seconds, load/core at most 0.10, and zero
swap/pageout growth. A violation makes the attempt `INVALID` and skips every
timing lane. First qualification requires two complete distinct cold-start
matrices with every attempt retained. Here a suite cold start means a fresh
top-level runner invocation, private snapshot, and newly spawned candidate
processes; it does not claim an OS reboot or cold filesystem cache.

Every finalized attempt has `attempt.json`, including an artifact digest map,
policy/runner/snapshot binding, runner exit code, and explicit
`PASS`/`FAIL`/`INVALID`/`ABORTED` status. `qualification-v3.json` considers the
chronological first two complete matrices for the exact policy+runner evidence
epoch. Later green matrices cannot replace an earlier complete failure. Seven
pre-epoch directories remain: four contain logs-only diagnostics and
three are empty top-level/snapshot handoff remnants. They are listed explicitly
but cannot count toward qualification because their overwritten machine JSON
cannot be recovered.

V3 keeps the representative kernel Standard `<5%` p95 gate. Dense Standard is
graded as wall/CPU nanoseconds per observation or public-effect record; short
DAP/debug/model/replay lanes use paired signed milliseconds; debugger serving
also retains five endpoint-class distributions; and an identical-arm A/A lane
blocks runs with p95 absolute noise above 2 ms or baseline drift above 2%.

```sh
benchmarks/runtime-tracing/run-all-v3.sh
```

Both current local preflight documents are `INVALID`: High Power Mode was not
enabled and the host exceeded the CPU-idle/load limits. No v3 timing result has
been promoted from either attempt, and two complete post-repair matrices remain
required.

## Single event-dense lane

```sh
python3 benchmarks/runtime-tracing/benchmark.py \
  --sema target/release/sema --warmups 3 --samples 60 --trace-level audit \
  --max-overhead-pct 350 --json-out result.json
```

The workload prints one `event.checksum` line so off/trace runs are compared
by stdout digest on top of the in-source `require` checksum; the harness
still verifies the off journal is empty and the trace journal carries at
least one event per iteration. (v2 adds that print — one extra journal record
in 12,001 — plus peak-RSS recording; the interleaved timing protocol is
unchanged from v1.)

## Gates

Fixed contract gates live in `gates.json` and are never derived from the run
they grade. The consolidator pins the complete gate-policy file digest, so a
candidate cannot loosen a threshold, drop a lane, or repoint a binding and then
grade itself against that edited policy:

- `event_dense_audit` median overhead <= 350% (calibrated release ceiling);
- `event_dense_standard` p95 overhead < 5%; a historical isolated 60-pair
  diagnostic passed at +2.12% p95, but it is not complete-suite evidence. The
  current full-suite verdict lives only in `results/summary.md`, and isolated
  lane results can never replace the required same-source nine-lane matrix;
- `kernel_standard_release` p95 overhead < 5% is additive representative
  evidence over 60 interleaved pairs and requires exactly 24
  `effect(op=observe.record)` records, so missing instrumentation cannot improve
  the measured verdict;
- compile-time no-journal binary relative to the otherwise-identical default
  journal-off binary: median **and** p95 overhead < 1%. Negative overhead is
  valid; an exact +1.0% result fails. The lane is mandatory and missing binary
  evidence is a hard failure.

The two 5% p95 gates use the strict comparison `< 5.0`; an exact 5.0% result
fails. The audit ceiling uses `<= 350.0`. Each fixed gate is bound to the exact
lane schema, protocol-config fingerprint, workload fingerprint, sample count,
trace level, metric protocol, and per-pair instrumentation contract. A binding
mismatch is blocking `NOT_COMPARABLE`, never a threshold pass.

`consolidate.py` also always grades the immutable v2 `budgets.json`. Its 14
numeric maxima are preserved from the v1 policy; the old measurements are
migration provenance, not claimed comparable baselines. The candidate run
cannot create or rewrite a budget. Missing, legacy, empty, duplicate,
malformed, non-finite, loosened, or incomplete budgets are blocking
`NOT_COMPARABLE`.

Every budget rule is bound to its metric protocol, exact workload-file and
aggregate fingerprints, exact protocol-config fingerprint, and exactly 60/3
measured/warmup pairs. All samples are retained: no outlier removal, early
stopping, or padding is permitted. A rerun is a new timestamped suite whose
raw log remains available. Using the 12,000-event workload for DAP may be
useful as an additive scaling diagnostic, but cannot replace the required
short DAP workload or its fixed-overhead budget. Changed protocol or workload
evidence is `NOT_COMPARABLE`, never graded against a convenient ceiling. Lane
records also include point-in-time host-load snapshots outside the timed path;
these diagnose contention but never normalize a contaminated run.

Consolidation requires the exact nine-lane manifest in `gates.json`; missing,
unexpected, duplicate, malformed, or blocked lanes fail. It recomputes every
protocol/workload/pair fingerprint and verifies every measured pair's event,
kind, and required-op identity. For the binary-baseline lane it additionally
requires exactly the `baseline` and `nojournal` binary identities, distinct
binary hashes, matching release/toolchain/version identity, exact feature
labels, deterministic equal stdout digests, and zero journal evidence from both
arms. Machine, full toolchain, and source identities are compared across lanes
and reported per lane when they differ. Git porcelain
status keeps its leading status bytes; generated result files are excluded from
the source-identity digest so writing the suite cannot invalidate its own tree
identity. The source digest also binds bounded tracked-diff bytes, bounded
untracked content, and exact executable harness/config file contents; the
consolidator compares its current source digest with every lane snapshot.
Missing or non-finite host-health fields are invalid v2 evidence.

Checked-in results with any earlier sample protocol remain `NOT_COMPARABLE`
and overall `FAIL`; only a future quiet-host, same-binary full 60/3 rerun can
replace them with release evidence.

`lane_runtime.py` computes overhead from per-round interleaved trace/off ratios,
not a ratio of unrelated marginal p95 values. Paired-ratio lanes also retain the
signed right-arm minus left-arm wall-time delta for every pair and its
`median_signed_delta_ms` / `p95_signed_delta_ms` summaries. Consolidation
recomputes these diagnostic values from the raw arm timings and fails closed on
missing or inconsistent evidence; gates and preserved budgets continue to use
their declared percentage metrics. Exit status of `run-all.sh` is nonzero when
any lane, contract gate, or graded budget fails. Do not gate on signed
millisecond deltas across machines.

## Limits

End-to-end regression lanes, not nanosecond microbenchmarks: process startup
and compiler/load work is included in both arms of every lane; the ratios
isolate the effect under test (event recording, DAP attachment, concurrent
serving, replay verification). Long-duration retention and multi-process
replay remain unmeasured.
