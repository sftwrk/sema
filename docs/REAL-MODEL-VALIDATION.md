# Real-model release validation

The portable Sema build links no model. Model-backed generation then fails loud
with a typed `ModelUnavailable` unless a `@provides("generate")` provider or a
configured real model resolves it — the built-in deterministic engine runs only
under an explicit opt-in (`[engine] deterministic = true` in `sema.toml`, or
`SEMA_DETERMINISTIC=1`) for hermetic tests, and is never a fallback for a
configured-but-failed real backend. Production native text generation instead
selects one manifest-bound bundle. Startup validates the bounded manifest
identity; artifact hashing, private snapshots, GGUF preflight, and model
allocation occur only after `model.load` authorization. Missing, corrupt,
incompatible, or oversized artifacts fail typed and never become deterministic
output. Direct `generate`/`tokenizer` paths remain an explicitly legacy
development mode.

## Conditional local gate

Build the public CLI with the optional backend and run the gate against an
already cached model:

```bash
RUSTC=/opt/homebrew/bin/rustc \
RUSTDOC=/opt/homebrew/bin/rustdoc \
CARGO_TARGET_DIR=/tmp/sema-real-model-release \
  /opt/homebrew/bin/cargo build --release -p sema-cli --features real-model --offline

SEMA_REAL_MODEL_BINARY=/tmp/sema-real-model-release/release/sema \
  scripts/test-real-model-e2e.sh
```

The script performs no network access. Its Python runs from the checkout's
`.venv` (or `PYTHON`); create it once with `python3 -m venv .venv`. It
records the CLI version and binary architecture, SHA-256 and size of both
artifacts, GGUF format version, selected device, and per-run wall time. It then
requires:

- two byte-identical greedy `sema infer` runs with the same prompt and seed;
- installation of the exact checked manifest into a temporary project and the
  same bytes through `SEMA_STRICT=1 sema run` using `[models] bundle`;
- `ModelNotFound`, `ModelCorrupt`, and `ModelResourceError` failures; and
- rejection of preflight, post-preflight load, generation-resource, and
  artifact-removal failures with no silent deterministic substitution.

Override `SEMA_REAL_MODEL_GGUF`, `SEMA_REAL_MODEL_TOKENIZER`, and
`SEMA_REAL_MODEL_MANIFEST` only with a mutually matching reviewed bundle. The
bounded preflight accepts GGUF v2/v3 and validates metadata counts, strings,
arrays, architecture dimensions, alignment, quantized row geometry, tensor
extents, aggregate raw bytes, and worst-case dequantized allocations before
Candle constructs the model. Prompt, generation, tokenizer, and model ceilings
remain independently enforced. Public generation builtins validate
`max_tokens`, prompt bytes, and temperature before provider/model/deterministic
dispatch; the lower-level `LocalModel` repeats those boundaries.

## Local backend evidence (2026-07-11)

The cached bundle used for the first gate is:

- `tinyllama-1.1b-chat.Q4_K_M.gguf`: 668,788,096 bytes, SHA-256
  `9fecc3b3cd76bba89d504f29b616eedf7da85b96540e490ca5824d3f7d2776a0`;
- `tinyllama-tokenizer.json`: 1,842,767 bytes, SHA-256
  `bcd04f0eadf90287bd26e1a183ac487d8a141b09b06aecb7725bbdd343640f2e`.

The latest focused run used a fresh Mach-O arm64 release built with Homebrew
Rust/Cargo 1.92.0 for `aarch64-apple-darwin`. Two deterministic GGUF-v3 Metal
inferences took 8.221 s and 7.801 s and produced byte-identical output. The
offline installer published the exact full-digest content-addressed generation,
and the strict manifest-bound project run matched the CLI bytes.
Missing, corrupt, oversized, and missing-bundle probes failed with their
expected typed categories. This is local current-source evidence, not a signed
or published release artifact.

These local files are gitignored and are not release artifacts. The conditional
gate therefore proves the backend seam on this host; it does not replace clean
machine, multi-platform, installer, model-license, or artifact-provenance gates.
The gate stages reviewed GGUF/tokenizer bytes under the temporary project,
installs their canonical manifest, and uses only project-relative bundle
configuration. Runtime loading rejects absolute, parent, symlink, and
non-regular artifacts, then retains bounded descriptors/private snapshots so
later path replacement cannot change inference bytes. Repository-ID
non-generation backends are release-disabled rather than consulting mutable
Hugging Face cache references or alternate repositories.

Restricted launchers can expose an empty Metal device list. Candle 0.8.4's
constructor indexes that list and can panic, so Sema now enumerates devices
before calling it and selects CPU when none is available. A restricted direct
CLI run completed on CPU, while an ordinary host run continued to use Metal;
the launcher-specific panic is no longer an open blocker.

Post-preflight failures now propagate as typed model errors through ordinary and
streaming generation, batching, `simulate def`, tool loops, native code
generation, and healing. Explicit embed, caption/vision, VQA, OCR, STT, and
streaming-STT configuration also fails closed with a typed error when its backend
is unavailable and no provider resolves it — there are no silent placeholders for
audio or image (`SttError`/`VisionError`), and the built-in deterministic engine
substitutes only under the explicit opt-in (`[engine] deterministic = true` /
`SEMA_DETERMINISTIC=1`) for hermetic tests, never for a configured backend.
Providers retain first precedence, including streaming, and are definitive: a
provider error or invalid result never grants a native or deterministic fallback.

Remote batch request, worker, UTF-8, and response-shape failures are typed and
fail the batch atomically instead of becoming assistant text. Both public model
CLIs use one strict parser that rejects unknown, dangling, and duplicate flags.
A valid GGUF-v3 header with invalid deeper content and an artifact removed after
config validation both fail without deterministic output. The remaining release gap is
clean-machine multi-platform execution, model license/provenance, complete
installer lifecycle evidence, performance, and redistribution—not a known
silent fallback in the covered local runtime seams.

## Immutable installer slice (2026-07-12)

`packaging/models/manifest-v1.json` now binds the two proven TinyLlama files to
full 40-character upstream revisions, exact sizes, SHA-256, Apache-2.0 claims,
backend/serialization identity, and immutable provenance URLs. The standard-
library-only installer rejects duplicate or unknown fields, mutable revisions,
unsafe paths, unreviewed licenses/serializations, non-HTTPS or unapproved
redirects, truncation, oversize, digest mismatch, and symlinked destinations.
It downloads every member into one private same-filesystem staging generation,
syncs and re-verifies it, then atomically publishes the directory. Existing
valid generations survive every failed attempt; offline mode performs no
network call and re-hashes the complete generation. Fourteen focused
adversarial tests cover those contracts, configuration rollback, and
root/parent namespace substitution. Unix mutation is descriptor-relative;
Windows fails typed before mutation until its handle, reparse-point, ACL, and
durability gates are implemented.

The manifest deliberately reports `release_complete: false`. MiniLM, Whisper,
native BLIP/TrOCR/Moondream, and Python adapters are not end-to-end manifest
bound and therefore remain disabled as production native repository-ID
backends. BLIP-base and SpeechT5 candidate weights are pickle-only; TrOCR and
EasyOCR weight licensing remains unresolved; TTS also depends on an unpinned
vocoder and speaker-vector dataset; and the Python TTS adapter can silently
substitute a random speaker vector. Those backends remain no-ship and are not
written into generated configuration.

See [MODEL-BUNDLE.md](./MODEL-BUNDLE.md) for the verified candidate inventory
and the binding contract required before any additional backend is admitted.
