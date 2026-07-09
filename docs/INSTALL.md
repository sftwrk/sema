# Installing Sema

Sema is a single self-contained runtime (`sema`) plus an optional model bundle.
Three ways to install, on macOS, Linux, and Windows.

## 0. From PyPI (`pip install sema-lang`)

```bash
pip install sema-lang        # or: uv tool install sema-lang
sema run myproject
sema add numpy               # install a PyPI package, usable natively from Sema
```

A maturin-built wheel ships the `sema` binary (fast, portable — no ML stack; the
`real-model` GPU variant is a separate wheel / a source build). Packaging config
in `packaging/pypi/`.

## 1. From source (works everywhere Rust does)

```bash
# macOS / Linux
git clone <repo> && cd sema
scripts/install.sh                     # builds + installs `sema` to ~/.local/bin
scripts/install.sh --with-models --features real-model   # + GPU model backend + bundle
```

```powershell
# Windows (PowerShell)
scripts\install.ps1                     # builds + installs sema.exe to %USERPROFILE%\.sema\bin
scripts\install.ps1 -Features "real-model"
```

Requires [Rust](https://rustup.rs). The default build has **no ML dependency**
(fast, portable); `--features real-model` links the candle GPU backend
(Metal on macOS, CUDA/CPU elsewhere).

## 2. Prebuilt installers (release path — cargo-dist)

The repo is configured for [`cargo-dist`](https://opensource.axo.dev/cargo-dist/)
(`[workspace.metadata.dist]` in `Cargo.toml`), the standard tool for shipping a
Rust CLI as prebuilt, installable artifacts for all three OSes:

```bash
dist plan          # show the artifact matrix
dist build         # build local artifacts for this host
```

On tag, CI produces per-OS artifacts + a one-line installer:

```bash
# macOS / Linux
curl --proto '=https' -sSf https://<release-url>/sema-installer.sh | sh
# Windows
irm https://<release-url>/sema-installer.ps1 | iex
```

**Honest status:** the cargo-dist config and the from-source installers are in
place and work. Producing the *signed + notarized* artifacts (Apple Developer ID
notarization for the `.pkg`, Authenticode signing for the `.msi`) is release
engineering that runs in CI with signing credentials — it is set up here but not
executed in this repo. That is the only gap between "builds and installs today"
and "double-click installer in the OS."

## 3. The model bundle

```bash
scripts/get-models.sh      # fetches the text model + writes a default sema.toml
```

This pulls the small default set (see [`sdk/models.toml`](../sdk/models.toml)):
text (TinyLlama-1.1B GGUF) and the embedding/STT/vision/OCR/TTS model names.
Text + embeddings run natively on candle; the vision/OCR/STT/TTS capabilities use
small HuggingFace models via the Python bridge and need the SDK extras:

```bash
pip install "transformers[torch]" pillow soundfile datasets
```

Every model is swappable in `sema.toml` (`[models]`) — this is a balanced default,
not a lock-in.

## Verify

```bash
sema run examples/graphrag          # a full app in Sema
sema run examples/sdk-demo          # the SDK (text/embeddings/agent)
```
