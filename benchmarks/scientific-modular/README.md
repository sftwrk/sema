# Modular scientific-operation evidence

This directory is an operation-exclusive local benchmark for
`domain_ops.construct_modular`. It does not alter or participate in the nine
runtime-tracing release lanes, and its output does not promote the scientific
ledger.

The harness measures `modint` and `Modular` through parse/check, tree-walker and
bytecode-VM execution, journal off and standard tracing, first and warm runs,
peak RSS and page-fault allocation proxies. The fixed workload includes large
positive and negative integers and moduli 2 and $2^{63}$, and returns tagged
JSON. Separate fixtures require loud tensor, matrix, and Python-bridge
rejection.

Run the bounded local lane on a native macOS arm64 build:

```bash
python3 benchmarks/scientific-modular/test_benchmark.py
python3 benchmarks/scientific-modular/benchmark.py \
  --sema /absolute/path/to/release/sema \
  --rustc /absolute/path/to/rustc \
  --cargo /absolute/path/to/cargo \
  --json-out benchmarks/scientific-modular/results/local-macos-arm64.json \
  --report-out benchmarks/scientific-modular/results/local-macos-arm64-report.json
```

Only an exact checked-in 30-sample, 3-warmup protocol may emit
`sema.scientific-benchmark-evidence-shard/v1`. Any `--samples` or `--warmups`
override emits `sema.scientific-diagnostic-report/v1` and no shard. Before a
run, requested output paths are atomically tombstoned so an interrupted or
failed run cannot leave stale PASS evidence.

Each qualifying shard binds the raw, failure-free qualifying report digest.
That report contains all measurements, every fixed phase result, and the exact
checked-in qualifying manifest. `aggregate_shards` requires the raw report for
each shard, current identity, exact native runner/triple/binary-format mapping,
and one coherent macOS arm64, Linux x86-64, and Windows x86-64 shard before it
emits the internal `sema.scientific-benchmark-matrix/v1`. Canonical shipping
machine evidence is separately archive-bound by the release workflow.

A shard is `PASS` only when every measurement, artifact, tagged-output, and
structured rejection invariant passes and source/test/protocol/manifest/tree/
binary identity is unchanged across the run.
Generated files under `results/` are excluded from the tree digest to avoid a
self-referential artifact hash; no other dirty or untracked source is excluded.

Release CI separately runs `scripts/scientific_machine_evidence.py` against the
exact Sema CLI extracted from each cargo-dist 0.32 archive. Extraction selects
one manifest-declared CLI artifact, verifies its SHA-256, snapshots the bounded
archive privately, rejects unsafe ZIP/tar members, and publishes atomically.
Native macOS-arm64, Linux-x86_64 GNU, and Windows-x86_64 MSVC executors emit
internal v3 shards. The aggregator recomputes every checkout, report, and binary
identity; publishing requires the archive/report-bound canonical
`domain_ops.construct_modular-machine-evidence-v3.json`, its three matching raw
report files, and immediate release-archive revalidation. Platform requirements
are independent of GitHub runner labels: local evidence records its actual OS
release, architecture, selected toolchain, and administrator-backed executor
provenance. Same-ISA native VMs require explicit backing-host provenance;
emulation, Wine, and ARM substitutions are not native or performance proof.
See [the native v3 contract](../../docs/INSTALL.md#native-scientific-evidence-identity-v3)
for CLI/schema details. Historical extraction/correctness results and retained
`results/` files are not rewritten or promoted by this schema migration. All
three current-source native proofs remain required, not hosted-job success.

Structured rejection acceptance is typed kind plus `runtime-self-repair` stage,
not diagnostic wording: tensor and rank-2 tensor reject with `TypeError`, and
Python bridge arguments reject with `BridgeArgumentError` before preflight.
Actual diagnostics remain in the digest-bound raw reports. The archive-bound
nine-case correctness protocol is not the fixed scientific performance protocol.
