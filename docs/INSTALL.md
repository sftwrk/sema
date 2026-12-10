# Installing Sema

Sema targets a self-contained runtime (`sema`) plus an optional model bundle
through three planned or implemented install channels. Current clean lifecycle
evidence is local macOS arm64 only; Linux, Windows, and Intel macOS remain
release gates.

## 0. PyPI wheel (planned release channel)

```bash
# After a verified wheel is published:
pip install sema-lang        # or: uv tool install sema-lang
sema run myproject
sema add numpy==2.4.6        # exact PyPI version, resolved into a hash lock
```

The `sema-lang`, `sema-lang-sdk`, and `sema-lang-native` projects are not
currently reserved or published on PyPI; their JSON endpoints returned 404 on
2026-07-11, which is point-in-time evidence rather than ownership. The local
release gate builds each sdist, safely extracts and rebuilds it, compares wheel
semantics, and installs it in an isolated CPython 3.12.12 environment. Owner
reservation, Trusted Publisher setup, publish/fetch-by-digest, and the supported
platform matrix remain required before these commands are release evidence. Use
the source installer below today.

The `sema-lang-native` candidate is CPython-3.12-only and GIL-bound;
thread-safe runtime ownership and free-threaded/abi3t qualification remain
release blockers.

## 1. From source (implemented; platform matrix incomplete)

```bash
# macOS / Linux
git clone <repo> && cd sema
scripts/install.sh                     # builds + installs `sema` to ~/.local/bin
scripts/install.sh --offline           # locked build using only the Cargo cache
scripts/install.sh --features real-model                 # + GPU model backend
scripts/install.sh --rollback          # swap back to the previous verified binary
```

```powershell
# Windows (PowerShell)
scripts\install.ps1                     # builds + installs sema.exe to %USERPROFILE%\.sema\bin
scripts\install.ps1 -Features "real-model"
```

Requires [Rust](https://rustup.rs). The default build has **no ML dependency**
(fast, portable); `--features real-model` links the candle GPU backend
(Metal on macOS, CUDA/CPU elsewhere).

The macOS/Linux source installer stages and verifies the new executable, copies
the live binary into a same-directory staged backup, and atomically renames the
new executable over the live path without first removing it. An interruption
before that final rename therefore leaves the old executable available. It
rejects symlinked install destinations/backups and built artifacts whose binary
header does not match the exact native Cargo host target. An interruption-safe
recovery copy preserves the displaced generation across install and rollback
publication. It retains exactly one prior binary as
`sema.previous`; `--rollback` verifies and stages both sides before replacing
the live path, so a successful operation is reversible without a rebuild. A custom
`CARGO_TARGET_DIR` is honored rather than assuming `target/release`.
Source builds always use `Cargo.lock`; `--offline` additionally forbids Cargo
from accessing the network.

The PowerShell installer likewise forces the exact native Cargo target, rejects
existing reparse points, verifies PE architecture plus exact bounded
`sema --version` execution before and after publication, and retains flushed
digest/version transaction evidence for restart recovery. The reusable release
gate is wired to execute its adversarial lifecycle under Windows PowerShell 5.1
and PowerShell 7 on native Windows x86_64 MSVC with native CPython 3.12.12.
`windows-2025` is the GitHub scheduling label, not the qualification identity.
The same lifecycle must pass on a genuine local or same-ISA native VM executor;
Windows remains unqualified until that evidence exists, regardless of hosted
job availability. Wine, ARM Windows translation, and cross-compilation alone
cannot satisfy it.

## 2. Prebuilt installers (release path — cargo-dist)

The repo is configured for [`cargo-dist`](https://opensource.axo.dev/cargo-dist/)
(`[workspace.metadata.dist]` in `Cargo.toml`), the standard tool for shipping a
Rust CLI as prebuilt, installable artifacts for all three OSes:

```bash
dist plan          # show the artifact matrix
dist build         # build local artifacts for this host
```

The pinned `dist` 0.32.0 workflow lives at `.github/workflows/release.yml`.
Its generated artifact jobs depend on the repository-owned reusable
`.github/workflows/release-gate.yml`, which runs the locked Rust workspace
suite, both conformance validators and their adversarial tests, formatting, and
grammar-drift checks before any archive is built.
A unified release tag such as `v0.1.0` plans two applications in lockstep:
the portable `sema` CLI and `sema-lsp`. The optional, platform-sensitive
`sema-model` utility is deliberately excluded from this default matrix.
Successful tag CI is intended to produce per-OS artifacts plus one-line
installers:

```bash
# macOS / Linux
curl --proto '=https' -sSf https://<release-url>/sema-cli-installer.sh | sh
# Windows
irm https://<release-url>/sema-cli-installer.ps1 | iex
```

**Honest status:** `dist plan` and the exact cargo-dist release-surface validator
pass for three target triples, and every referenced GitHub Action is pinned to
an immutable commit. The release workflow is security-owned and intentionally
sets `allow-dirty = ["ci"]`; cargo-dist therefore refuses
`dist generate --mode=ci --check` instead of overwriting the hardened custom
jobs. Its permissions, action pins, artifact/evidence dependencies, upload
allowlist, and publishing boundaries are checked by
`scripts/security-release-gate.sh`, but this is not a generated-workflow drift
check. The generated artifact matrix is dependency-gated on the reusable
release checks; this wiring, both workflow parses, and the locked package
metadata validate locally. A native arm64 macOS host build produced
checksum-bearing CLI and LSP
archives; both generated shell installers installed and ran the expected Mach-O
binaries, and a corrupted archive was rejected by its embedded SHA-256.
Each native artifact cell is additionally wired to copy the checksum-verified
packaged CLI into an isolated empty prefix with a scrubbed home and environment,
then require exact `--version`, `sema check`, a strict embedded-stdlib run, and
a successful sealed-journal replay comparison.
That cross-platform gate is incomplete until all three native cells actually
pass against the same source and protocol. Hosted success is not required when
the same gates pass locally; a macOS result is not Linux or Windows evidence.
Producing and exercising signed/notarized artifacts in clean platform
environments, upgrades and rollback per target, and the Windows PowerShell
5.1 plus 7 lifecycle remain separate release gates. Actual GitHub signing and
attestation uploads require their genuine authorized provider identity and are
publication operations, not local flags or fabricated OIDC/bundles.

### Native scientific evidence identity (v3)

The required qualification platforms remain exactly `macos-arm64`
(`aarch64-apple-darwin`, Mach-O arm64), `linux-x86_64`
(`x86_64-unknown-linux-gnu`, ELF x86_64 GNU/glibc), and `windows-x86_64`
(`x86_64-pc-windows-msvc`, PE x86_64). No ARM Linux/Windows, emulator, Wine,
or cross-built executable substitutes for the required native execution.
A same-ISA native VM is admissible only with explicit backing-host provenance.
User-space OS probes cannot disprove hidden emulation: unknown backing CPU or
virtualization provenance remains incomplete, never manufactured evidence.

`scripts/scientific_machine_evidence.py shard` requires `--platform`,
`--target-triple`, `--root`, `--binary`, `--python`, `--archive-metadata`,
`--out`, `--report`, and the new `--executor-provenance`, `--rustc`, `--cargo`
paths. There is no `--runner` alias. The selected toolchain must be Rust/Cargo
1.98.0 and the interpreter native CPython 3.12.12. The provenance JSON has
exactly these keys: `kind` (`local` or `github-actions`), `id` (actual executor
identifier), `environment` (`physical` or `native-vm`),
`physical_architecture` (`arm64` or `x86_64`), and `basis` (the administrator or
platform evidence establishing that execution environment). Do not fill this
with guessed identities merely to make a gate run.

The producer records `executor.provenance`, observed `executor.host`
(`system`, `release`, `version`, `machine`, `os_version`, `libc`), selected
`executor.tools` (`rustc` and `cargo`, each with `path`, `binary_sha256`,
`version_stdout`, `version_stderr`), and `executor.github` (null locally).
Rustup proxies are resolved to the selected toolchain executables before version
probing and hashing: tool paths and digests identify compiler/Cargo bytes, not
the rustup launcher. Native macOS Python may be universal2 when its bounded
Mach-O architecture table contains a valid ARM64 slice and the interpreter
actually reports ARM64 execution. This does not relax the packaged Sema CLI
requirement for a strict thin ARM64 Mach-O, or permit translated execution.
A real Actions executor additionally records `server_url`, `repository`,
`run_id`, `run_attempt`, `job`, `runner_name`, `runner_os`, and `runner_arch`
from its execution context. This is provenance, not cryptographic attestation.
For example Darwin 25 records Darwin 25 and its actual macOS product version;
it does not claim to be `macos-15` or prove macOS 15 compatibility.

Shard, raw-report, and final contracts are respectively
`sema.scientific-platform-evidence-shard/v3`,
`sema.scientific-machine-evidence-report/v3`, and
`sema.scientific-machine-evidence/v3`; the changed protocol is
`sema.scientific-machine-evidence-protocol/v2`. Archive extraction retains its
unchanged v1 contract. Final evidence is
`domain_ops.construct_modular-machine-evidence-v3.json` with one
`domain_ops.construct_modular-machine-evidence-v3.<platform>.report.json`
per required platform. All three executor records, native binary headers,
archive/member hashes, clean commit/tree, workload/protocol/tool identities,
and replayed raw report digests must agree across producer and consumers.
Old v2 artifacts are historical only; there is no compatibility fallback.

Tensor/matrix rejection qualifies as `TypeError`; the Python bridge argument
boundary qualifies as `BridgeArgumentError`, before bridge preflight. Both
require the actual `runtime-self-repair` stage in tree and VM. Diagnostic
wording is retained with the hashed report but is not the acceptance contract.
These nine correctness cases do not replace scientific performance's fixed
30-sample/3-warmup protocol or the independent controlled-host performance gates.

## 3. The model bundle

```bash
python3 -m venv .venv                # once: the helper's Python runs in .venv (or set PYTHON)
scripts/get-models.sh                # install the immutable native text subset
scripts/get-models.sh --offline      # re-hash an already installed generation
```

The helper now validates
[`packaging/models/manifest-v1.json`](../packaging/models/manifest-v1.json),
downloads only full-commit Hugging Face URLs over approved HTTPS redirect
hosts, enforces exact byte counts and SHA-256, and publishes the complete pair
as one private, content-addressed generation under `models/bundles/`. A failed
download cannot replace an existing generation. Cached and offline use re-hash
every artifact. `sema.toml` is created only when absent and points directly to
that immutable generation; an existing file is always preserved.

The generated `sema.toml` points at the real bundle and does **not** enable the
built-in deterministic engine. For a hermetic deterministic run with no model, opt in
explicitly with `[engine] deterministic = true` (or `SEMA_DETERMINISTIC=1`,
LANGUAGE §5.38); otherwise model-backed generation/`simulate`/judging fail loud
(`ModelUnavailable`/`SimulationUnavailable`/`SemanticJudgeUnavailable`) when no
model or `@provides` provider is configured — never a silent fallback.

The checked-in v1 manifest/artifact set intentionally contains only the locally bound
TinyLlama GGUF and tokenizer. It is marked `release_complete: false` with
explicit embed/OCR/STT/TTS/vision/VQA gaps. The broader candidate catalog is
described in [`sdk/models.toml`](../sdk/models.toml), but those repository-ID
backends currently select Hugging Face cache `refs/main`, and the Python
adapters use unrevisioned first-use downloads. They are not installed or added
to configuration by this helper. Python development adapters still require:

```bash
pip install "transformers[torch]" pillow soundfile datasets
```

This closes mutable download and partial-publication defects for the native
text subset, not the whole model release gate. Runtime revision/digest binding
for repository-ID backends, safe-format and weight-license qualification,
offline clean-machine inference for every enabled backend, rollback selection,
concurrent-install serialization, hard-crash stage/quarantine scavenging, a
cumulative cache bound, and multi-platform evidence remain open.
`scripts/install.sh --with-models` therefore still fails closed.
The complete identity invariant, verified candidate inventory, and next-schema
acceptance contract are in [MODEL-BUNDLE.md](./MODEL-BUNDLE.md).

## Verify

```bash
sema run examples/graphrag          # a full app in Sema
sema run examples/sdk-demo          # the SDK (text/embeddings/agent)
SEMA_INSTALL_TEST_BINARY="$(command -v sema)" scripts/test_install.sh
```

## Local workflow qualification and publication

`scripts/workflow_gate.py` is the canonical, nonpublishing implementation of
job-sized workflow phases. The GitHub YAML files are pinned setup/transport and
permission adapters, not independent command recipes. A completed local
qualification can authorize the separately governed source push and Cortex
publication; waiting for GitHub-hosted success is not itself a prerequisite.
All source/security/packaging/platform and documented software integration gates
remain mandatory. Explicit operational limits below are not software PASS claims.

Use an isolated recursive checkout at `WORK/source`, checked out at the exact
candidate commit. `WORK` contains private temp, UV, npm, source-analysis, scientific
Cargo-target, and evidence roots; the checkout's own `target` is private to that
work root. Never point a phase at a shared developer checkout or an active
build's target directory. On GitHub, a branch run's `verify` restores the
previous run's test builds of the same pull request (`target/debug`, the
scientific target, the Cargo registry) into its own work root, so a push
recompiles only the workspace crates; every test still runs. A tag never
restores a cache, and the compiled subjects always build in empty directories
(`validate_workflow_structure.py` enforces both). Materialize every declared submodule recursively
using existing authorized read authentication. The dispatcher never reads a
credential store, embeds credentials, modifies global Git/npm/rustup defaults,
or uses an allow-missing oracle switch.

The command interface is:

```text
"$SEMA_WORKFLOW_PYTHON" scripts/workflow_gate.py PHASE --source WORK/source --work WORK
    [--tool NAME=ABSOLUTE_EXECUTABLE] [--tag EXISTING_TAG]
    [--target TARGET] [--language LANGUAGE]
    [--executor-provenance FILE]
    [--lane-evidence LANE=ABSOLUTE_PATH ... | --lane-evidence-dir DIRECTORY]
    [--verification-tools CALLER_TOOLS_JSON]
    [--lane-subjects CALLER_LANE_SUBJECTS_JSON]
    [--binary-build-receipt CLI_BUILD_JSON]
    [--runtime-probe-build-receipt PROBE_BUILD_JSON]
    [--receipt FILE ... | --receipt-dir DIRECTORY] [--reuse RECEIPT]
```

Repeat `--lane-evidence LANE=ABSOLUTE_PATH` to supply canonical
`sema.software-lane-evidence/v1` inputs. The final-software-qualification phase forwards each selection
unchanged to the canonical corpus reader and retains exact receipt bytes/digests; concrete
lane validators check source/manifest/compiled-subject/tool/artifact identities
and the lane-specific proof. It never accepts a generic `pass: true` field.
`--lane-evidence-dir DIRECTORY` is a transport convenience for a directory of
canonical receipt JSON files; it does not change acceptance. The release wrapper can receive a caller-produced same-run
`software_lane_artifact`, containing the selected canonical receipts and their
unchanged relative artifact trees. Missing mandatory producer evidence is
INCOMPLETE, not an optional lane.

Final and full qualification require all four explicit selections:
`--verification-tools`, `--lane-subjects`, `--binary-build-receipt`, and
`--runtime-probe-build-receipt`. The tool-authority JSON is passed unchanged to
the corpus reader; receipt-selected tools never gain caller authority. Preserve
the current validator's Pillow environment and the exact lexical managed Python
selection for each lane. Hosted transport accepts a separate
`verification_tools_artifact` containing `verification-tools.json`; it neither
discovers/trusts tools from lane receipts nor silently provisions a substitute.
Missing tools, authorities, or evidence remain INCOMPLETE.
The exact JSON schema is `sema.software-verification-tools/v1`, with `defaults`
containing only absolute `node` and `git` paths and `lanes` containing exactly
`quarks-upstream-oracle`, `biology-live-atomic`, and `biology-decode`, each with
an explicit absolute `python` authority. The corpus reader supplies flat
defaults to build/ordinary-lane validators and defaults plus the selected lane's
Python to those three environment-verifying lanes; other overrides are refused.

`--lane-subjects` is a caller-owned JSON object mapping exactly all fourteen
software lane IDs to absolute paths of the actual compiled CLI for each lane.
It is forwarded unchanged and its bytes are bound by final/full receipts and
reuse. The corpus reader independently validates each lane against that selected
CLI and its genuine canonical build evidence, requiring every lane's source to
equal the portable CLI/probe source. Default, no-journal, real-model, and native
platform variants are not interchangeable and need not have identical bytes.
`--binary` and `--runtime-probe` identify only the portable subjects, not a
universal lane binary. Executable authority is never inferred from receipt
fields. Hosted transport accepts a separate `lane_subjects_artifact` containing
`lane-subjects.json`; missing selections remain INCOMPLETE.

`verify` issues genuine `sema.software-build/v1` CLI and `examples_run`
receipts with the same `real-model` feature set through
`software_lane_evidence.py build`, retaining
their sibling build-work logs and content-addressed inputs. The documentation
receipt only describes those actual compiler bytes; it is not build evidence.
Transfer `evidence/verify/cli-build.json`, `examples_run-build.json`, and their
complete sibling retained trees with the compiled subjects. Build cache/home/tmp
directories are excluded from transport, never substituted for retained inputs.
The portable CLI and probe must match both source and build features; the
canonical qualifier compares their genuine build receipts. Different
default/no-journal/real-model variants are admitted only through explicit lane
subjects, never as a mismatched portable pair.

Run the actual phases: `plan`, `security`, `verify`, `tooling`,
`windows-installers`, one `native-artifacts` for each configured target,
`scientific-merge`, `global-artifacts`, `prehost-assembly`, one `security-analysis`
for each of Rust, JavaScript/TypeScript, Python, and Actions, and the mandatory
`final-software-qualification`. The initial `verify` is explicitly partial: it
runs all Rust/scientific/formal/package checks and produces portable corpus
evidence with phase status `IMPLEMENTATION_PASS`, while `software_status` and
`full_status` remain INCOMPLETE. This unblocks genuine downstream SDK/native/
performance producers without claiming release qualification. After those
producers, `final-software-qualification` independently admits all fourteen
software lanes; it is also mandatory on PRs. `full` consumes all same-candidate
receipts, revalidates transferred open-SAST and software evidence without
rerunning costly scientific tests, and revalidates the final native archive proof. It does
not silently execute a foreign platform, replace missing receipts, or publish.
`tooling` receives the actual `verify` CLI, receipt, probe/corpus artifacts;
`scientific-merge` receives all three native shard/binary/report/archive-metadata
sets; `global-artifacts` and `prehost-assembly` receive the canonical cargo-dist
outputs. Artifact transfer must preserve relative paths and reject conflicting
bytes. `full` fails on omitted/duplicate phases or languages, stale source,
missing command evidence, changed logs, or changed output digests.

Every phase writes `WORK/evidence/PHASE/receipt.json`, complete stdout/stderr and
actual command/exit/tool/source/input/output identities. Native and analysis keys
include their target/language. Failure is `INCOMPLETE` with a nonzero exit; full
corpus failure artifacts remain retained. A receipt is an evidence index, not a
signature. Trusted transport and an owned work root remain necessary. `--reuse`
requires the same phase/tag/input selections, unchanged candidate commit/tree/
gitlinks, unchanged selected executable bytes and unchanged output/log bytes;
a same-name binary or a past GitHub success is not enough.
Full reuse traverses and revalidates prerequisite receipts and their complete
retained outputs/logs/semantic inputs, then uses the same canonical SAST, corpus,
and native-release proof path as fresh full qualification. Unchanged JSON index
bytes do not authorize missing or changed underlying artifacts. Tooling binds
the actual documentation receipt and compiler bytes, and full checks those
bindings against the selected verify outputs.

### Real setup prerequisites

Select CPython 3.12.12, Rust/Cargo/rustdoc 1.98.0, uv 0.9.17, Lean 4.10.0, a native
C/linker toolchain, Node 22.14.0 for `verify`, and Node 24.21.0 with npm 11.13.0
for `tooling`. The exact selected Lean path is exported as
`SEMA_LEAN_TEST_BINARY`; managed-formal Gold proof does not promote development
PATH execution into production trust. Explicit `--tool` selections preserve
venv and launcher identity. `--tool python-3.14.7=ABSOLUTE_INTERPRETER` selects an
already provisioned exact Quarks runtime before the locked environment sync.
The portable dist bootstrap requires `SEMA_DIST_BIN_DIR`, accepts a caller-owned
`SEMA_DIST_TEMP_ROOT`, retains its checksum-pinned download/extraction, and only
writes `GITHUB_PATH` when that adapter output is present.

`verify` uses locked `.github/science-oracles`, `.github/framework-oracles` and
`.github/quarks-oracle` environments. The latter two add genuine AutoGen
agentchat/core/ext 0.7.5, LangGraph 1.2.14/langchain-core 1.4.9, and the actual
Quarks oracle dependencies, not transient pip installs. Quarks uses managed
CPython 3.14.7 and the immutable `sftwrk/omegaXiv-v3` checkout
`6ee2b2c9745e44a5fd3fdeb5209fea87561ba457`. Authorized repository read access must
already be configured for the execution environment. A local authenticated
read does not establish that an Actions token can read that private upstream.
Both new locks enter the exact security/OSV discovery inventory, Python license
evidence/inventory and the nonredistributed oracle surface; that classification
does not authorize shipping their dependencies. Out-of-policy declarations
remain explicit review debt, not fabricated license clearance.

The owner-approved source-analysis gate uses Semgrep Community Edition 1.180.0
for Rust, Opengrep 1.30.2 for JavaScript/TypeScript and Python, and zizmor 1.30.1, with
mandatory Rust, JavaScript/TypeScript, Python and Actions analyses and retained
tool/rule/source-bound results. It replaces the proprietary CodeQL path rather
than pretending that an unestablished CLI license or disabled Code Scanning API
has been qualified. The replacement does not claim equivalent query coverage,
interprocedural depth or CodeQL PASS. Tool/rule coverage and limitations are
explicit in the canonical SAST evidence. No proprietary compatibility phase,
bundle download, proprietary upload adapter or Code Scanning write permission remains.
The canonical tool/rule/source/license identities live in `security/sast/`;
`--allow-tool-download` explicitly authorizes checksum-pinned setup downloads,
or `--sast-asset-dir` selects already authenticated local assets. The Actions
language phase also executes the real-engine adversarial fixture suite.
Dependency/security/provenance gates are unchanged and still mandatory.

The default corpus release command requires explicit `software_status: PASS`.
Selected-entry/runtime-only evidence remains software-INCOMPLETE; portable PASS
is not a release substitute. All fourteen software lanes require current
concrete acceptance: Quarks upstream; Lean development; library models; real
multimodal SDK; GraphRAG serving; Magna live; biology live/calibration/decode;
runtime-tracing performance; scientific-modular performance; Python/Node host
SDKs; and pilot showcase. Canonical validators admit actual source-bound
proofs or return an exact missing prerequisite, never unconditional external
PASS or a historical/mixed-source receipt.

The four explicitly approved nonblocking operational lanes are
`lean-production`, `robotics-hardware`, `crisis-live-model-routing`, and
`trial-regulatory-export`. Production-trusted Lean, robot commissioning, agency
live routing and human-approved regulatory export remain visibly `UNQUALIFIED`
unless actually qualified. Receipts and the `full` workflow summary preserve
raw `software_status`, `operational_status` and `full_status`; software PASS does
not promote full qualification, which remains INCOMPLETE while any operational
qualification is absent. All other software lanes and fixed benchmark protocols
remain mandatory. Correctness shards do not replace performance evidence.

### Native proof is distinct from GitHub signing

Native v3 evidence retains the exact macOS-arm64, Linux-x86_64 GNU, and
Windows-x86_64 MSVC target/binary contracts. `--executor-provenance` is the
reviewed administrator/platform declaration described above, not a fabricated
GitHub runner label. Physical or same-ISA native VM execution may establish
platform proof; emulation, Wine, foreign cross-builds and a lone Darwin result
cannot. Windows lifecycle still exercises native CPython process-tree handling,
Windows PowerShell 5.1 and PowerShell 7. Modern Darwin evidence does not claim
macOS 14 compatibility. Native codesigning/notarization and generated-installer
clean-platform upgrade/rollback acceptance remain separate requirements.

### Explicit, idempotent publication

Tag pushes and manual dispatch default to qualification only. Publishing requires
manual `publish: true` on an existing tag, successful full qualification and the
sole privileged `host` job. Per-tag concurrency never cancels an active release.
The shared `scripts/publish_release.py` defaults to inspection; `--publish` is an
explicit external-mutation authorization, never inferred from GitHub variables.
It requires `--qualification-receipt` and `--prehost-receipt`, binding the
complete software qualification to the exact intended payload before any GitHub
API operation. It validates the remote tag's peeled candidate commit, final current hosted
surface and native evidence, then cryptographically verifies each subject with
`gh attestation verify` against the exact repository, signer workflow, source
commit/ref and SLSA/SPDX predicates. JSON bundle shape alone is not verification.

An existing release is reusable only when tag/commit/title/notes/prerelease,
complete asset names, sizes and SHA-256 digests match. A rerun reuses that
release's genuine verified bundles rather than generating different signatures.
Conflicting metadata/bytes and unowned partial releases fail closed. There is
no clobber, deletion, tag creation/retargeting or partial-state takeover. GitHub
OIDC signing, attestation uploads, GitHub release mutation and Cortex
production deployment remain separately authorized external operations. The
local dispatcher never manufactures OIDC identity or signature bundles.

The final reader command is `examples_manifest.py qualify --root ROOT --binary
CLI --runtime-probe PROBE --portable-evidence REPORT --evidence FINAL
--verification-tools AUTHORITIES_JSON --lane-subjects LANE_SUBJECTS_JSON
--binary-build-receipt CLI_BUILD_JSON
--runtime-probe-build-receipt PROBE_BUILD_JSON --lane-evidence LANE=PATH ...`.
The dispatcher obtains CLI/probe paths from its
source-bound `subjects.json`, derived from actual Cargo messages, not a guessed
executable glob. Final output is the distinct `examples-software-qualification.json`;
original portable report bytes and historical argv are never rewritten. Corpus
evidence is v2 only. `--portable-artifacts ROOT` relocates retained artifact trees
through the canonical reader's bounded relative resolution and hash checks.

Fresh native executions legitimately have different v3 executor/run evidence.
Publication idempotency therefore means reuse of the retained, fully qualified
original subject set: exact matching existing bytes return `already-published`;
fresh conflicting bytes fail closed. It does not assert that fresh native runs
produce byte-identical historical reports. Scratch workflow artifacts are
attempt-scoped and are not release assets.
`workflow_artifacts.py` is a read-only hosted transport adapter, not a second
qualification engine or a local-release prerequisite. It resolves exact artifact
IDs from the actual successful producing job attempt, including each matrix cell
independently, verifies same-run/commit metadata and archive digests, and refuses
ambiguous, expired, conflicting, or newer-failed producer selections. Consumers
never rebuild merely because their own `run_attempt` increased. Uploads contain
only their own phase evidence, not stale downloaded prerequisite copies; identical
payloads can be reused, but no transport file is overwritten.
