# Sema runtime benchmark lanes

Whole-process benchmarks for the Sema runtime's observation spine. Every lane
records the same identity block (machine, toolchain versions, binary sha256,
build-tree revision + dirty state, workload sha256), interleaves its A/B arms
(order flips every sample, >= 5 alternations), reports medians and
nearest-rank p95 for wall time, CPU, and peak RSS (rusage via `wait4`, page
faults as the allocation proxy), verifies identical-result digests across
arms, and emits a machine-readable JSON record next to the human summary.

## Lanes

| lane | script | A vs B |
|---|---|---|
| `event_dense_audit` / `event_dense_standard` | `benchmark.py` | journal `off` vs `audit`/`standard`, 12,000 observation boundaries per run |
| `kernel_dominant_audit` | `lane_runtime.py` + `workloads/kernel` | journal `off` vs `audit`; native matmul-dominated compute, 24 boundaries |
| `model_seam_audit` | `lane_runtime.py` + `workloads/model-seam` | journal `off` vs `audit`; 250 rounds through the deterministic MockEngine (`semantic.*` = `model.invoke`, `embed` = `model.embed`) |
| `dap_attached` | `lane_dap.py` + `workloads/dap` | plain `sema run` vs the same project executed to completion under a scripted framed DAP session (no breakpoints) |
| `debug_web_serving` | `lane_debug_web.py` + `workload/` | fresh run with `sema debug serve` idle vs the same run while N scripted HTTP reads (healthz/manifest/events pages/sources) hit a served finished run |
| `replay_verification` | `lane_replay.py` | fresh run vs `sema debug replay <project> --against <run-dir>`; records an honest `blocked` result while the verb is absent |

## Run everything

```sh
benchmarks/runtime-tracing/run-all.sh            # builds with the pinned toolchain
benchmarks/runtime-tracing/run-all.sh --sema /path/to/release/sema --skip-build
```

Pinned toolchain defaults: `/opt/homebrew/bin/cargo`, `RUSTC=/opt/homebrew/bin/rustc`,
`RUSTDOC=/opt/homebrew/bin/rustdoc`, `CARGO_TARGET_DIR=/tmp/sema-target-perflanes`.
Consolidated output lands in `results/consolidated.json` + `results/summary.md`;
large raw per-lane logs land under `.sema/raw/<stamp>/` (gitignored).
`SEMA_BENCH_BUILD_TREE` names the tree the binary was built from when it is
not this checkout (recorded in each lane's `source` block).

## Single event-dense lane

```sh
python3 benchmarks/runtime-tracing/benchmark.py \
  --sema target/release/sema --warmups 3 --samples 20 --trace-level audit \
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
they grade:

- `event_dense_audit` median overhead <= 350% (calibrated release ceiling);
- `event_dense_standard` p95 overhead < 5% (contract: "standard <5% p95 on
  the release benchmark");
- journal-off vs a **no-journal binary** < 1% — reported `NOT_MEASURABLE`
  while no compile-time journal-elision build variant exists.

`consolidate.py` grades those gates, and additionally:

- when `budgets.json` predates the suite run, grades every lane against the
  recorded historical budgets (ratcheted ceilings);
- when it does not exist, records this run's overheads as the baseline
  (`x1.25 + 1pp` headroom) that future runs are graded against — a run never
  grades itself against budgets it just wrote.

Exit status of `run-all.sh` is nonzero when any lane, contract gate, or
graded budget fails. Do not gate on absolute milliseconds across machines.

## Limits

End-to-end regression lanes, not nanosecond microbenchmarks: process startup
and compiler/load work is included in both arms of every lane; the ratios
isolate the effect under test (event recording, DAP attachment, concurrent
serving, replay verification). Long-duration retention and multi-process
replay remain unmeasured.
