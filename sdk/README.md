# Sema SDK

The maintained Sema capability module is `sema/src/ai.sema`, installed as the native local package **sema_sdk**, version **0.1.0**. Consumers import `sema_sdk.ai`; example projects do not maintain their own ai modules.

## Install the local package

From each consumer project directory run `sema add /absolute/path/to/repository/sdk/sema`. This uses the existing native package mechanism and creates ignored runtime materialization under `.sema/packages/sema_sdk`. Fresh isolated release roots repeat this installation from the admitted canonical source; they never copy a project's caches or installed environment.

Operations: chat, ask, complete, chat_stream, chat_batch, embed_text, similarity, caption, vqa, ocr, transcribe, speak, transcribe_streaming, speak_streaming, chat_mm, voice_reply.

## Explicit evidence profiles

- sdk-demo uses declared scripted generation and length-vector embedding providers. Its synthetic weather tool proves actual invocation, Berlin arguments, synthetic result, and no action for an unknown tool. These checks are consumer protocol evidence, not live weather or model accuracy evidence.
- sdk-multimodal defaults to the explicitly named fixture bridge. The checked-in image has a verified digest. Its WAV has 4,000 alternating PCM samples at 16kHz; it is not generated speech. Exact text roundtrip and WAV/container checks establish bridge/file behavior, not STT/TTS accuracy.
- Select `SEMA_SDK_MULTIMODAL_BACKEND=real` for actual canonical inference. There is no fallback to fixtures. Real outputs are checked as real outputs, never compared with fixture phrases.

## Managed Python environment

`scripts/build-sdk.sh` requires uv 0.9.17 and synchronizes `python/uv.lock` with CPython 3.12.12. Direct locked model pins include transformers 5.12.1, torch 2.14.1 (official CPU index), and setuptools 83.0.0. The SDK build backend and build group also use setuptools 83.0.0; Torch's runtime requirements permit this same version without a dependency override or conflicting extra. Set the consumer `[python] bin` to the absolute `sdk/python/.venv/bin/python` interpreter.

The lock does not qualify model downloads, platforms, licenses, or OCR/TTS packages. easyocr, soundfile, torchvision and sacremoses remain explicitly unverified dependencies. Actual OCR/TTS release acceptance is BLOCKED until these packages and assets are qualified; installing models extras is not proof of those capabilities.

Real text, streaming multimodal composition, and native speech consumers additionally require a real-model CLI build and configured genuine text/native Whisper model assets. HF vision and speech adapters require admitted model assets and download/license access. Missing prerequisites fail closed, never convert into a portable PASS.

Host APIs sema-lang-native and the Node napi addon embed the runtime Session. Both provide string calls, typed JSON calls, module selection, explicit idempotent close and rejection after close. Managed installed-binding smoke tests exercise actual exports and parsed terminal journals; SDK script fixtures do not substitute for those host tests.

## Bootstrap and acceptance

`scripts/build-sdk.sh --package-only` uses the existing `SEMA_BINARY` to install the canonical package into both examples; it does not compile a CLI or install models. `--models` additionally synchronizes the pinned Python environment. For isolated acceptance, admit only each consumer's source/config/data and `sdk/sema/{sema-pkg.toml,src/ai.sema}`, then invoke `sema add` from that fresh consumer root. Check, runtime and silver assurance must all resolve that same installed package. Never restore vendor copies or introduce a path-dependency loader.

The text consumer persists `sdk-receipt.json` from its caller, not from its pure callback. The receipt contains two captured Berlin actions, the actual tool arguments/result, the newline-delimited tool-result marker, distinct batch outputs and the input-sensitive `embedding_short=[1.0,1.0]` / `embedding_long=[4.0,1.0]`. The strict release lane requires `strict_denied=true` and `unknown_boundary=StrictDegrade`; receipt JSON must equal the returned report. Portable success establishes protocol behavior only.

Real `chat_mm` image composition needs an admitted native caption model/provider, and audio composition needs native STT/Whisper or a genuine transcription provider. These are distinct from the Python HF adapters. Real reports must retain source/asset identities, selected model/provider/backend, actual output paths and parsed WAV metadata. Nonempty strings establish invocation sanity, not inference accuracy. The genuine CMU-Arctic speaker dataset is required for SpeechT5; no random embedding fallback exists.

Installed Python lifecycle acceptance runs through `packaging/pypi/validate_packages.py --smoke sema-lang-native`; the Node equivalent is `node crates/sema-node/tests/host-lifecycle.cjs ABSOLUTE_ADDON.node` under Node22.14.0. Both require actual built bindings, exercise module/string/public-JSON/error/default-argument boundaries, and parse unique terminal journals after close. Neither script builds an addon. Pilot host acceptance is separately documented in `pilot/SHOWCASE.md`. These commands are acceptance instructions, not a statement that they passed.

## Source-bound software lane evidence

`scripts/software_lane_sdk.py` supplies the five mandatory software producers
`python-host-sdk`, `node-host-sdk`, `pilot-showcase`, `real-sdk`, and
`library-model` to the common `software_lane_evidence.py` receipt runner. The
runner binds the exact source/manifest, actual tool bytes, package build
provenance, model/cache inputs and relative work artifacts; a unit-test PASS or
caller-supplied status cannot substitute for installed consumer behavior.

The installed consumers retain actual returned values, exception messages and
unique closed-session journals. Validation independently checks the journal
SHA-256 chain, terminal completion, close-idempotence snapshots and exact
consumer command/artifact inventory. Producer work is fresh and process-group
owned; all finite children are stopped/reaped, including on errors/timeouts.
Missing built wheel/addon, interpreter, native model support, cache asset or
viewer dependency is an incomplete error, never a skipped successful lane.

Pilot evidence requires genuine causal initialize/advance frames, ordered
detection/adaptation/recovery, Rerun 0.34.1 recording decoded through the catalog
API, and an owned rendered Chromium web-viewer session. It is neither host-only
viewer proof nor human visual/hardware qualification. Rerun/datafusion,
Playwright, Pillow and a provisioned Chromium executable must be installed; no
software lane downloads a browser or model. The two explicit viewer ports must
be free, distinct and cannot use port 8790.

`real-sdk` uses the installed canonical Python adapters and native package with
native manifest-bound generation and genuine Python BLIP/Whisper/
MiniLM providers through the published capability seams. Disabled native
repository-ID loading remains disabled; provider-backed composition/stream
callbacks are not evidence of native Candle vision/Whisper execution. It retains
decoded image metadata, real nontrivial 16-kHz mono PCM audio and changed/missing
media rejections. Supply an offline HF cache and genuine CMU-Arctic speaker data.
EasyOCR requires preprovisioned admitted detector/recognizer files and refuses
missing or corrupt weights rather than downloading them. Nonempty model output
is invocation evidence only; it is not an accuracy score.

`library-model` uses small explicitly supplied Book/Paper inputs, native model
assets confined to `library/models/**`, complete editing with unchanged source
budgets and a transparent `judge.bounded` native-generation adapter. The
isolated configured model declarations name the actual weight digest, not
placeholder MiniCheck identities; calibration remains
`unestablished-contract-only`. Both complete drafts undergo full independent
structural/provenance/redaction checks, native settled-turn receipts reconcile
with actual metering, and oversized Unicode inputs must refuse without
provider/model/weights/context work or draft writes. The canonical source
fixtures, Gold property coverage and semantic thresholds are not weakened.
Model initialization is authorized only by the companion narrow
`model.load("library/models/**")` policy/effect declarations after admission;
pre-admission tokenizer preparation must not load weights or invoke a model.
Library soft monitors explicitly use hash embeddings, which count as neither
real embedding nor calibration evidence. Actual invocation/protocol success does not establish semantic
calibration, scientific validity or publication approval. All operational
approval flags remain false.

Published SDK effect rows explicitly declare native model loading and the
transitive process/filesystem/FFI effects of genuine Python providers; callers
retain responsibility for authorizing those effects. The real lane never
disguises a Python provider as a pure or native-Candle capability.

