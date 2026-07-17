# Installing Sema

Sema targets a self-contained runtime (`sema`) plus an optional model bundle
through three planned or implemented install channels. Native cargo-dist
lifecycle evidence now covers local macOS arm64 and local Linux x86_64. The
three Python candidates also pass clean Linux x86_64 source-rebuild and install
validation; the hosted three-platform lifecycle remains open.

## 0. PyPI wheel (planned release channel)

```bash
# After a verified wheel is published:
pip install sema-lang        # or: uv tool install sema-lang
sema run myproject
sema add numpy==2.4.6        # exact PyPI version, resolved into a hash lock
```

The `sema-lang`, `sema-lang-sdk`, and `sema-lang-native` projects are not
currently reserved or published on PyPI; their JSON endpoints returned 404 on
2026-07-11, which is point-in-time evidence rather than ownership. On Linux
x86_64, the current local release gate builds each sdist, safely extracts and
rebuilds it, proves direct/rebuilt wheel equivalence, and installs the result in
an isolated CPython 3.12.12 environment. Owner reservation, Trusted Publisher
setup, publish/fetch-by-digest, and the supported platform matrix remain
required before these commands are release evidence. Use the source installer
below today.

The `sema-lang-native` candidate is CPython-3.12-only and GIL-bound;
thread-safe runtime ownership and free-threaded/abi3t qualification remain
release blockers.

## 1. From source (implemented; platform matrix incomplete)

```bash
# macOS / Linux
git clone <repo> && cd sema
scripts/install.sh                     # builds + installs `sema` to ~/.local/bin
scripts/install.sh --offline           # locked build using only the Cargo cache
scripts/install.sh --features real-model                 # + portable CPU model backend
scripts/install.sh --features real-model-metal           # + macOS Metal model backend
scripts/install.sh --rollback          # swap back to the previous verified binary
```

```powershell
# Windows (PowerShell)
scripts\install.ps1                     # builds + installs sema.exe to %USERPROFILE%\.sema\bin
scripts\install.ps1 -Features "real-model"
```

Requires [Rust](https://rustup.rs). The default build has **no ML dependency**
(fast, portable). `--features real-model` links the portable candle CPU backend;
on macOS, `--features real-model-metal` explicitly enables Metal with CPU fallback.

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
and PowerShell 7 on `windows-2025`; that hosted job has not yet run, so Windows
remains unqualified.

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
metadata validate locally. A native arm64 macOS host build produced checksum-
bearing CLI and LSP archives; both generated shell installers installed and ran
the expected Mach-O binaries, and a corrupted archive was rejected by its
embedded SHA-256. A current local Linux x86_64 cargo-dist build produced CLI
archive SHA-256
`bab3574fb9c2590ea18b95c6b3fd2720f259b17b8286297b1453a9c6977e71bc`
and LSP archive SHA-256
`7349bc43491293333a3514e4e9a850d01a36dbc7cbc502b6d586b3222f60a523`.
Both checksum files verified; the packaged CLI passed digest, isolated install,
version, check, strict embedded-stdlib run, and sealed replay validation. Its
source-installer install/replace/failure/rollback/symlink/argument lifecycle
also passed. Each native artifact cell is additionally wired to repeat the
packaged CLI validation with a scrubbed home and environment.
That complete cross-platform gate remains workflow configuration until the
hosted matrix has completed.
The reusable gate has not yet run on a GitHub-hosted Linux runner, and the full
workflow has not yet completed a tag-triggered GitHub release. Stable tags fail
closed before upload: while signing is unavailable, publication is restricted
to explicitly unsigned `vX.Y.Z-preview.N` tags. Producing and exercising
signed/notarized artifacts in clean macOS, Linux, and Windows environments,
testing upgrades and rollback per target, and proving the PowerShell lifecycle
remain release gates. GitHub artifact attestations are not enabled because this
is a private personal repository, a configuration GitHub does not support for
attestations. Local macOS and Linux evidence is not hosted three-platform
shipping evidence.

## 3. The model bundle

```bash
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
