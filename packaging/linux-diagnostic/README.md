# Linux container diagnostic (packaging/release de-risk lane)

Honestly-labeled container evidence that de-risks the hosted Linux release
lane of the v0.1 platform matrix. Everything this lane produces carries the
schema `sema.linux-container-diagnostic/v1`, the literal field
`hosted_runner_evidence: false`, and a machine-checked claims block — the
fail-closed validator in this directory rejects any report that drops or
weakens those markers.

## What this evidence IS

- A **native-architecture container diagnostic**: an ephemeral `ubuntu:22.04`
  container on a local Docker Engine daemon (Docker Desktop, `linux/arm64`,
  no CPU emulation for the native lane), with pinned rustup-installed
  Rust **1.98.0** and deadsnakes CPython **3.12**.
  This is the current qualification target, not a relabeling of historical
  Rust1.92.0 reports. The pinned Cranelift0.136.2 requires Rust≥1.96.
- Proof that, on an Ubuntu 22.04 userland with the pinned toolchain, the
  locked Sema source: builds `sema-cli` + `sema-lsp` release binaries with
  zero warnings, passes focused runtime smoke tests, passes representative
  release example gates (`check`, strict `run`, `assure --grade silver`),
  produces member-bound `tar.xz` archives and an exactly-binding checksum
  ledger, and survives the source installer install/replace/rollback
  lifecycle — with the produced binaries **proven** `aarch64` by decoding the
  ELF `e_machine` field (value 183), never by trusting a label.
- A second, clearly separated **best-effort `cpu-emulated-diagnostic`** lane
  that repeats the same gates under `--platform linux/amd64` (Rosetta/QEMU
  beneath the native arm64 daemon, ELF `e_machine` 62 asserted). It is
  time-bounded; a slow or unavailable emulator yields an explicit
  `partial`/`skipped` report with the recorded cause, never a fake pass.

## What this evidence IS NOT

- **NOT hosted-runner evidence.** The release contract requires the hosted
  matrix `macos-arm64` (macos-14) / `linux-x86_64` (ubuntu-22.04) /
  `windows-x86_64` (windows-2025); none of those can be produced from this
  machine. In particular the native lane here is `aarch64-unknown-linux-gnu`,
  which is not even a release target — these archives are diagnostics, not
  release artifacts.
- **NOT a runner identity.** No runner name is claimed; the validator rejects
  any `runner*` key anywhere in a report.
- **NOT promotion evidence.** No `impl/conformance.json` or
  `impl/scientific-conformance.json` row may cite these reports, and nothing
  here promotes any surface to `shipping`.

## Files

| File | Runs on | Purpose |
| --- | --- | --- |
| `run-linux-diagnostic.sh` | host | Driver: preflight, clean source copy, base-image digest pinning, bounded image builds, recorded networked `cargo fetch`, offline gate containers, report assembly/validation, cleanup |
| `Dockerfile` | image build | ubuntu:22.04 (digest-pinned per run) + checksum-verified rustup-init 1.29.0 + Rust 1.98.0 + deadsnakes CPython 3.12 |
| `container_gates.py` | container | Ordered gate list; emits the report fragment + incremental `gates.jsonl`; self-enforces the time bound |
| `lanes.py` | both | Single source of truth for lane constants, size ceilings, ledger format |
| `assemble_report.py` | host | Wraps the fragment with daemon/source/driver identity into the final report |
| `validate_report.py` | host | Fail-closed schema validator (`--table` prints the per-gate table) |

## Usage

```sh
# native lane (required end-to-end):
packaging/linux-diagnostic/run-linux-diagnostic.sh --lane native

# best-effort emulated lane, reusing the copy and caches:
packaging/linux-diagnostic/run-linux-diagnostic.sh --lane emulated --skip-copy

# both lanes in one invocation:
packaging/linux-diagnostic/run-linux-diagnostic.sh
```

Flags: `--time-bound-seconds N` (per-lane gate bound, default 5400),
`--build-bound-seconds N` (per-image build bound, default 3600),
`--keep-image` (retain the diagnostic images for iteration), `--skip-copy`
(reuse the existing clean copy). `SEMA_DIAG_PYTHON` overrides the host
CPython 3.12 used for assembly/validation. Typed exit codes are documented in
the driver header.

All outputs land under `target/tmp/linux-diagnostic/` (gitignored):
`src/` (the clean copy), `out/<lane>/report.json` (final report),
`out/<lane>/artifacts/` (diagnostic archives + `sha256.sum`),
`out/<lane>/logs/<gate>.log` (full per-gate logs), plus driver/build logs.

## Safety and hygiene

- The live tree is **never mounted**. The driver copies the source (minus
  `target/`, `.git/`, `models/`, `.sema/`, caches) to
  `target/tmp/linux-diagnostic/src` with bounded ceilings (≤ 250k files,
  ≤ 2 GiB) and mounts that copy **read-only**; gates run on a container-local
  copy of the copy.
- Gate containers run with `--network none`. The only post-image-build
  network use is the recorded `cargo_fetch_locked` gate, which populates a
  shared registry cache (`target/tmp/linux-diagnostic/cargo-home`) used
  offline by both lanes.
- Containers are ephemeral (`--rm`, `sema-linux-diag-*` names); the driver's
  exit trap force-removes any leftovers and (unless `--keep-image`) removes
  the two `sema-linux-diagnostic:*` image tags. The shared `ubuntu:22.04`
  base image is left in the local store as cache; remove it manually with
  `docker rmi ubuntu:22.04` if desired.
- `cargo build -q` alone cannot enforce "0 warnings", so the containers
  export `RUSTFLAGS=-Dwarnings` **and** the build gate counts `^warning`
  lines in the captured log (0 required).

## Gate list

| Gate id | Proves | Mirrors |
| --- | --- | --- |
| `cargo_fetch_locked` | locked dependency graph resolvable; only recorded network use | `Cargo.lock` discipline |
| `workspace_copy` | snapshot copies cleanly into the container workspace | — |
| `toolchain_identity` | rustc 1.98.0, host triple, CPython 3.12, Ubuntu 22.04, `uname -m` — all decoded, not assumed | release toolchain pins |
| `release_build_zero_warnings` | `cargo build -q --release --locked --offline -p sema-cli -p sema-lsp` exits 0 with 0 warning lines under `-Dwarnings` | "0 warnings" build gate |
| `elf_machine_sema`, `elf_machine_sema_lsp` | decoded ELF64/LE `e_machine` equals the lane CPU (183 aarch64 / 62 x86_64) | machine-evidence CPU-header rule |
| `smoke_lib_observation`, `smoke_lib_journal`, `smoke_test_agent_circuit` | focused `sema-runtime` tests pass (≥ 1 test required per filter — exit 0 alone is not evidence) | W1 runtime smoke set |
| `example_check_*`, `example_strict_run_*`, `example_assure_silver_*` | `sema check`, `SEMA_STRICT=1 sema run`, `sema assure <dir> --grade silver` on `scientific-domains`, `finite-sets-logic`, `prime-sequence` | release example gates |
| `package_archive_sema_cli`, `package_archive_sema_lsp` | `{package}-{triple}.tar.xz` with members exactly `{root, root/README.md, root/<binary>}`, no symlinks/dupes/escapes, bounded sizes, README UTF-8, archived binary ELF re-asserted | `validate_non_rust_licenses.py:_validate_archive` |
| `checksum_ledger` | per-archive `.sha256` + unified `sha256.sum` reparse and bind exactly | dist checksum ledger rules |
| `installer_install` / `installer_replace` / `installer_rollback` | source installer lifecycle in-container (fresh install, replace preserving `sema.previous`, rollback restoring it; no staged-file residue) | `scripts/install.sh` |
| `installer_acceptance_suite` | `scripts/test_install.sh` transactional acceptance | installer acceptance |

Divergences from the raw gate phrasing, on purpose: `--locked --offline` are
added to every cargo invocation (hermetic, lockfile-authoritative);
`cargo test` cannot take two filters in one invocation, so the smoke set is
three focused invocations; `sema assure` takes the project dir **before**
`--grade` (the CLI reads the first non-flag argument as the directory).

## Report schema — `sema.linux-container-diagnostic/v1`

Exact top-level keys (no extras, all required; `validate_report.py` enforces
everything below):

| Field | Type / constraint |
| --- | --- |
| `schema` | literal `"sema.linux-container-diagnostic/v1"` |
| `label` | `"container-diagnostic"` (native lane) / `"cpu-emulated-diagnostic"` (emulated lane); must match `lane` |
| `lane` | `"native-arm64"` \| `"cpu-emulated-amd64"` |
| `hosted_runner_evidence` | literal `false` |
| `claims` | `{is: [str…], is_not: [str…]}`, nonempty; `is_not` must explicitly disclaim hosted-runner evidence |
| `generated_at` | ISO-8601 timestamp with timezone |
| `driver` | `{script, host_os, host_arch}` — the host that drove Docker (recorded, no identity claimed) |
| `docker` | `{server_version, server_os: "linux", server_arch: "arm64", operating_system, platform_requested (= lane platform), network, run_name, image}` |
| `docker.image` | `{reference, id: sha256:<64hex>, base_reference: "ubuntu:22.04", base_digest: repo@sha256:<64hex>}`; may be `null` only when `status = "skipped"` before an image existed |
| `source` | `{repo_root, commit: 40hex, dirty_files ≥ 0, cargo_lock_sha256: 64hex, copy_path, file_count > 0, total_bytes > 0, exclusions[], copied_at}` |
| `toolchain` | `{rustup, rustc, cargo, python, rustc_semver: "1.98.0", host_triple (= lane triple), container_uname_machine (= lane machine), os_pretty_name ~ "Ubuntu 22.04"}`; `null` only when the run did not complete |
| `time_bound_seconds` | int > 0 (self-enforced inside the container) |
| `status` | `"complete"` (all gates reached a verdict) \| `"partial"` (time bound / signal interrupted) \| `"skipped"` (lane never produced gates) |
| `status_cause` | `null` iff `complete`, else nonempty reason |
| `gates[]` | `{id: snake_case unique, description, command, status: PASS\|FAIL\|SKIP, exit_code: int\|null (null required for SKIP), duration_seconds ≥ 0, detail}`; SKIP detail must start `cascade:` or `time-bound:`; a `complete` report cannot contain time-bound skips and must have ≥ 1 gate |
| `binaries[]` | `{name ∈ {sema, sema-lsp} unique, sha256: 64hex, size_bytes > 0, elf: {class: 2, data: 1, machine_value/machine_name = lane values}, asserted_machine: true}`; required entry per passed `elf_machine_*` gate |
| `archives[]` | `{name = {package}-{lane triple}.tar.xz, sha256: 64hex, size_bytes > 0, members = [root, root/README.md, root/<binary>], member_check: "PASS"}`; required per passed `package_archive_*` gate |
| `checksum_ledger` | `{file: "sha256.sum", sha256: 64hex, entries = exact archive→digest map}`; `null` unless its gate passed |
| `durations` | `{image_build_seconds ≥ 0, gates_seconds ≥ 0}` |

Additional global invariant: no `runner`, `runner_id`, `runner_name`, or
`runner_label` key may appear anywhere in the document.

Validate any report with:

```sh
python3.12 packaging/linux-diagnostic/validate_report.py \
  target/tmp/linux-diagnostic/out/native-arm64/report.json --table
```
