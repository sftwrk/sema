# PerfLanes — W7 tracing/runtime benchmark lanes (wave 1.5)

## Evidence identity

| item | value |
|---|---|
| binary | `/tmp/sema-target-perflanes-main/release/sema` (release, `-p sema-cli`) |
| binary sha256 | `3f502ee2d6bdbafa…` (full value in `results/consolidated.json`) |
| build exit codes | `cargo build -q --release -p sema-cli` = 0 (0 warnings); suite `run-all.sh` = 1 (one honest gate FAIL, below) |
| toolchain | cargo 1.92.0 (Homebrew), rustc 1.92.0 ded5c06cf (Homebrew), `RUSTDOC=/opt/homebrew/bin/rustdoc`, `CARGO_TARGET_DIR=/tmp/sema-target-perflanes-main`, python 3.12.12 |
| build tree | `ee64bf98` + wave-1.5 working-tree state (dirty=true; sibling lanes' landed edits incl. DbgSource replay + config fix; dirty paths recorded per lane JSON) |
| machine | Darwin 25.1.0 arm64 (Apple Silicon) |
| protocol | interleaved A/B, order flipped every sample (≥5 alternations: 20 samples event lanes, 12 others), medians + nearest-rank p95, wall + rusage via `wait4` (peak RSS, CPU, page-fault allocation proxy), identical-result digests per lane |
| caveat | sibling lanes compiled concurrently on this host; interleaving defends the ratios, absolute ms are noisier than a quiet box |

## Numbers (medians; full distributions in `results/`)

| lane | arm A | A (ms) | arm B | B (ms) | overhead med | overhead p95 | RSS A→B (MB) | identity |
|---|---|---|---|---|---|---|---|---|
| event_dense_audit (12k boundaries) | journal off | 47.96 | audit | 84.85 | +76.9% (1.769×) | +81.0% | 6.94→7.05 | stdout ✓, off=0 ev, trace=24,005 ev/5.29 MB |
| event_dense_standard | journal off | 47.92 | standard | 87.77 | +83.2% | +72.5% | 6.93→7.01 | stdout ✓, kind-seq stable |
| kernel_dominant_audit (matmul 200², ×24) | journal off | 422.59 | audit | 428.88 | **+1.49%** | +6.6% | 8.36→8.41 | stdout ✓, closed-form checksum |
| model_seam_audit (250 rounds MockEngine, `model.invoke`/`model.embed`) | journal off | 47.83 | audit | 51.24 | +7.1% | +9.8% | 6.69→6.75 | stdout ✓, pinned seam checksum 12994 |
| dap_attached (scripted framed client, no breakpoints) | direct run | 55.53 | DAP session | 55.24 | −0.5% (noise) | +0.6% | 6.45→6.72 | DAP stdout ✓, journal kind-seq direct==attached (4,005 ev both), exitCode 0 |
| debug_web_serving (480 HTTP reads total) | fresh run, server idle | 88.60 | fresh run + 40 reads/sample | 92.26 | +4.1% | +0.6% | 7.00→7.01 | manifest/page digests byte-stable, HTTP kind-seq == disk journal |
| replay_verification (`sema debug replay --against`) | fresh run | 37.83 | replay verify | 72.25 | 1.910× | 1.66× | 6.43→6.91 | exit 0 (match), replay stdout stable |
| HTTP read latency | — | — | — | — | median 11.99 ms, p95 21.79 ms | — | — | all 200, mixed healthz/manifest/events/sources |

Per-event trace cost (event-dense, median): **audit 1.54 µs, standard 1.66 µs**.

## Gate verdicts (fixed contract gates, `gates.json` — not tuned)

| gate | threshold | measured | verdict |
|---|---|---|---|
| event-dense audit median overhead | ≤ 350% (calibrated ceiling) | +76.9% | **PASS** (was 2.324× at calibration; now 1.769×) |
| standard p95 on the release benchmark | < 5% | +72.5% | **FAIL — honest** (see finding 2) |
| journal-off vs no-journal binary | < 1% | — | **NOT_MEASURABLE**: no compile-time journal-elision cargo feature exists; building one = runtime change (out of scope for this lane) |
| historical budgets | ratchet | — | baseline recorded to `budgets.json` (×1.25 +1pp headroom) — grades **future** runs, not the run that wrote it |

Suite exit 1 = the standard-gate FAIL propagating, by design. All 7 lanes executed end-to-end green with recorded numbers and passing identity checks.

## Hot-path findings for Main

1. **HEAD release binaries reject every quoted `sema.toml` string.** `config.rs` consumed the opening quote inside `debug_assert_eq!(chars.next(), …)` (both `parse_basic_string` and `parse_literal_string`); release builds compile the assert out, so `level = "audit"` etc. fail with "trailing content". Already fixed in-wave (working-tree config.rs hoists the side effect); I class-scanned the workspace for other side-effectful `debug_assert!(…next())` — none remain. Worth a regression test that runs a **release** binary against a quoted config.
2. **Standard-level tracing costs the same as audit per event (1.66 vs 1.54 µs)** — the base `journal.record` path (JSONL encode + append per `observe.record`) dominates; the audit hash chain and full-value payloads are nearly free by comparison. Consequently the "standard <5% p95" budget cannot hold on event-dense programs (12k boundaries → +72% p95); it holds easily where compute amortizes it (kernel lane +1.5% median at *audit*). Optimization target if the 5% budget is meant universally: the per-event encode/append path (batch/buffer coalescing, cheaper field encoding); alternatively scope the budget to boundary-rate-bounded workloads.
3. **DAP attachment is free at run scale** (−0.5% median, +0.6% p95): statement-level hook + framed transport with no breakpoints costs noise-level overhead, and the run journal is byte-shape identical (kind sequence) to a direct run.
4. **Read-only debug serving perturbs a concurrent run by ~4% median** (40 reads racing an ~90 ms run; +0.6% p95); HTTP reads: 12 ms median / 21.8 ms p95 including pagination over a 24k-event, 5.3 MB journal.
5. **Replay verification is 1.91× a fresh run** on the same project — it re-executes plus digests; fine as a gate, budget it accordingly in CI.
6. **Memory is flat and bounded**: peak RSS 6.4–8.4 MB across all lanes; audit adds ~0.1 MB (journal buffer); no growth signal across 20-sample sessions; minor-fault allocation proxy recorded per lane.

## Artifacts

- Consolidated: `sema/benchmarks/runtime-tracing/results/consolidated.json`, `results/summary.md`; per-lane `results/lane-*.json` (identity blocks incl. dirty-path lists).
- Raw logs: `sema/benchmarks/runtime-tracing/.sema/raw/20260710T211552Z/` (gitignored).
- Harness added: `lanelib.py`, `lane_runtime.py`, `lane_dap.py`, `lane_debug_web.py`, `lane_replay.py`, `consolidate.py`, `run-all.sh` (`bash -n` clean), `gates.json`, `budgets.json` (baseline), workloads `workloads/{kernel,model-seam,dap}`, `benchmark.py` v2 (adds RSS/CPU/faults, stdout-digest identity, p95 gate; interleaved timing protocol unchanged; workload prints one `event.checksum` line = +1 record in 12,001).
- Replay lane wired against DbgSource's landed `sema debug replay <project> --against <run-dir>` (probe auto-degrades to an honest `blocked` record if the verb is absent).
