# Sema runtime tracing overhead gate

This benchmark measures a fixed deterministic Sema program as whole processes:

- `sema check` reports compiler/front-end startup plus parse and static-check time.
- `sema run` with `[journal] level = "off"` is the runtime control.
- The same run with `minimal`, `standard`, or `audit` journaling measures trace cost.

The default audit lane crosses 12,000 observation boundaries and includes JSON encoding,
the audit hash chain, file writes, and the terminal journal flush/sync. The harness
verifies the control journal is empty, the trace journal contains at least one event
per iteration, and the workload's hard-coded checksum still holds. Off/on samples
alternate order to reduce thermal and cache-order bias.

## Run

Build Sema first, then pass the exact binary being evaluated:

```sh
python3 benchmarks/runtime-tracing/benchmark.py \
  --sema target/release/sema \
  --warmups 3 \
  --samples 20 \
  --trace-level audit
```

For the native Apple Silicon toolchain used during initial validation:

```sh
env RUSTC=/opt/homebrew/bin/rustc \
    RUSTDOC=/opt/homebrew/bin/rustdoc \
    CARGO_TARGET_DIR=/tmp/sema-target-native-arm64 \
  /opt/homebrew/bin/cargo build --offline -q -p sema-cli --release

python3 benchmarks/runtime-tracing/benchmark.py \
  --sema /tmp/sema-target-native-arm64/release/sema \
  --rustc /opt/homebrew/bin/rustc \
  --cargo /opt/homebrew/bin/cargo \
  --require-binary-arch arm64
```

The report distinguishes `uname`, benchmark-driver, Sema-binary, and Rust-host
architectures, and includes the binary hash, Sema/Rust/Cargo/Python versions,
workload hash, warmups, samples, median, nearest-rank p95, journal size, and event count.
`--json-out result.json` also emits a machine-readable v1 record.

## Relative gate

Do not gate on absolute milliseconds across machines. Gate on the trace median
relative to the journal-off median measured in the same interleaved run:

```sh
python3 benchmarks/runtime-tracing/benchmark.py \
  --sema target/release/sema \
  --max-overhead-pct 500
```

Exit status is nonzero when the threshold is exceeded. Calibrate the percentage on
the intended runner, retain enough headroom for normal variance, and use at least
20 samples in CI. The illustrative 500% ceiling is not universal; calibrate it from
the runner's release-build results. A tighter historical gate can consume `--json-out`
later without changing this benchmark's timing protocol.

## Limits

This is an end-to-end, event-dense regression gate, not a nanosecond microbenchmark.
It includes process startup and compiler/load work in both run lanes. Journal-off
still pays mandatory run-directory and manifest setup, so the ratio isolates event
recording rather than the whole run-store lifecycle. It does not measure resident
memory, model calls, DAP pause latency, debug-web rendering/network cost, multi-process
replay, or long-duration retention. Those require separate benchmarks; this lane
answers the narrower question: how much does bounded native runtime tracing add to an
otherwise identical deterministic Sema process?
