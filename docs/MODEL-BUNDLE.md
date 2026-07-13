# Model bundle and runtime identity contract

> **Status (2026-07-13): runtime-bound native-text slice; full bundle is NO-SHIP.**

This document is the authoritative handoff for making Sema model inference
reproducible from reviewed upstream bytes through the exact runtime load. The
checked-in [`manifest-v1.json`](../packaging/models/manifest-v1.json) currently
qualifies only manifest-bound TinyLlama text generation. The installer and Rust
runtime now enforce the same bounded v1 schema, use the full manifest SHA-256 in
the generation path and runtime cache key, and independently verify exact bytes
before native model construction. Schema v1 cannot declare a release-complete
bundle.

## Required identity invariant

A production model is identified by all of:

```text
capability + backend + repository + full revision + every artifact path,
size, SHA-256, serialization, license evidence + runtime configuration
```

The installer must verify that identity before atomic publication. The runtime
must independently bind the same manifest and load only those verified files.
Selecting Hugging Face cache `refs/main`, calling unrevisioned
`from_pretrained`, or downloading on first use breaks the chain even if an
earlier downloader happened to pin some bytes.

Hugging Face requires full-length commit hashes for commit-pinned downloads:
<https://huggingface.co/docs/huggingface_hub/en/guides/download#from-specific-version>.
Pickle model weights may execute code when loaded and are denied by the default
release policy: <https://huggingface.co/docs/hub/security-pickle>.

## Qualified v1 native-text artifacts

| Artifact | Immutable revision | Bytes | SHA-256 | Format/license |
|---|---|---:|---|---|
| `TheBloke/TinyLlama-1.1B-Chat-v1.0-GGUF` / `tinyllama-1.1b-chat-v1.0.Q4_K_M.gguf` | `52e7645ba7c309695bec7ac98f4f005b139cf465` | 668,788,096 | `9fecc3b3cd76bba89d504f29b616eedf7da85b96540e490ca5824d3f7d2776a0` | GGUF v3; Apache-2.0 metadata; community quantization |
| `TinyLlama/TinyLlama-1.1B-Chat-v1.0` / `tokenizer.json` | `fe8a4ea1ffedaf415f4da2f062534de366a451e6` | 1,842,767 | `bcd04f0eadf90287bd26e1a183ac487d8a141b09b06aecb7725bbdd343640f2e` | JSON; Apache-2.0 metadata |

Both immutable model-card sources, local files, backend/serialization identity,
and real-model E2E compatibility were independently reviewed. Upstream license
metadata is evidence, not final legal/redistribution clearance.

## Safe native candidates not yet runtime-bound

These artifact sets are byte-pin candidates. None is enabled by the v1
installer. Explicit non-generation repository IDs now fail typed at native
selection (after a registered provider gets precedence); future admission must
use a grouped manifest binding rather than `refs/main`.

| Capability/repository/revision | Required safe artifacts | Status |
|---|---|---|
| Embed — [`sentence-transformers/all-MiniLM-L6-v2`](https://huggingface.co/sentence-transformers/all-MiniLM-L6-v2/tree/1110a243fdf4706b3f48f1d95db1a4f5529b4d41) @ `1110a243fdf4706b3f48f1d95db1a4f5529b4d41` | `config.json` 612 B / `953f9c0d…8b41`; `tokenizer.json` 466,247 B / `be50c362…2037`; `model.safetensors` 90,868,376 B / `53aa5117…d9db` | Apache-2.0; safe artifact set ready; runtime manifest binding missing |
| STT — [`openai/whisper-tiny`](https://huggingface.co/openai/whisper-tiny/tree/169d4a4341b33bc18d8881c4b69c2e104e1cc0af) @ `169d4a4341b33bc18d8881c4b69c2e104e1cc0af` | `config.json` 1,983 B / `ffdccec4…9b98`; `tokenizer.json` 2,480,466 B / `27fc476b…a566`; `model.safetensors` 151,061,672 B / `7ebd0e69…2395` | Apache-2.0; native set ready; Python processor snapshot is larger |
| Vision — [`Salesforce/blip-image-captioning-large`](https://huggingface.co/Salesforce/blip-image-captioning-large/tree/353689b859fcf0523410b1806dace5fb46ecdf41) @ `353689b859fcf0523410b1806dace5fb46ecdf41` | `model.safetensors` 1,879,014,680 B / `ebc86758…8c6f` | BSD-3-Clause; matches the hardcoded native BLIP-large architecture, but the previously recorded `d241a60d…5c66` tokenizer came from the BLIP-base cache, not this revision. Exact tokenizer/config/processor provenance remains unverified, so this set is not admissible. |
| VQA — [`santiagomed/candle-moondream`](https://huggingface.co/santiagomed/candle-moondream/tree/79c9146a2371130ebf1d890ab7ed06d7dfff55be) @ `79c9146a2371130ebf1d890ab7ed06d7dfff55be` | `model-q4_0.gguf` 1,513,740,160 B / `cdde43dc…78c0` | Apache-2.0; optional native candidate. The previously recorded tokenizer was absent from this revision's local evidence and requires independent immutable-URL verification; mutable fallback must also be removed before admission. |

Hash abbreviations in this human table are display-only. Any admitted artifact
must use the full 64-character digest in a reviewed machine manifest.

## Explicitly blocked candidates

| Backend | Why it remains disabled |
|---|---|
| Python BLIP-base caption | Only `pytorch_model.bin` is published at revision `82a37760796d32b1411fe092ab5d4e227313294b`; pickle is denied. It also does not match the native BLIP-large architecture. |
| Python BLIP VQA | A safetensors artifact exists at revision `787b3d35d57e49572baabd22884b3d5a05acf072`, but the dependency was missing from the catalog and the adapter remains mutable/online. |
| Native TrOCR | `microsoft/trocr-small-printed` revision `04e994ab854b0089d4929f48c2b4dbe2ce78a340` has safe weights, but model-weight license metadata is absent and the runtime silently falls back to a separate RoBERTa tokenizer repository. |
| EasyOCR | CRAFT/CRNN archives are downloaded by the library on first use; separate weight licensing is unresolved and safe archive extraction is not integrated. |
| SpeechT5 TTS | SpeechT5 and HiFi-GAN weights are pickle-only; the adapter also needs the CMU-Arctic xvector dataset and silently substitutes a random speaker vector on failure. |

## Python candidates retained but not admitted

No Python model adapter is release-enabled. A read-only adapter audit found no
local model contract: model configuration does not reach the Python worker,
workers are network/write-enabled when ungoverned and entirely denied when
governed, remote exceptions lose their stable model error kind, and the checked
dependency extra contradicts its build verification. `local_files_only=True`
is necessary but cannot qualify this boundary without a network-denied,
read-only, resource-bounded worker.

Two safetensors candidates are retained for a future grouped schema. The hashes
below identify candidate bytes only; they are not redistribution approval or an
enabled backend.

**BLIP VQA base** — `Salesforce/blip-vqa-base` @
`787b3d35d57e49572baabd22884b3d5a05acf072` (BSD-3-Clause metadata):

| Artifact | Bytes | SHA-256 |
|---|---:|---|
| `config.json` | 4,559 | `689a09e2a9980b7fcad329271c032254fde23b1ee7a90c67b003e1867dc9c098` |
| `model.safetensors` | 1,538,800,584 | `33786eed34def0c95fa948128cb4386be9b9219aa2c2e25f1c9c744692121bb7` |
| `preprocessor_config.json` | 445 | `0aa66e2e9ac3ea3b5cd4388c35072e22db4e1cc1f96c7872bed07749c712ade1` |
| `special_tokens_map.json` | 125 | `b6d346be366a7d1d48332dbc9fdf3bf8960b5d879522b7799ddba59e76237ee3` |
| `tokenizer.json` | 711,396 | `d241a60d5e8f04cc1b2b3e9ef7a4921b27bf526d9f6050ab90f9267a1f9e5c66` |
| `tokenizer_config.json` | 592 | `48d1c9120fe61c9741286050189b030e936f23797a65fd0a179078661e1c43bb` |
| `vocab.txt` | 231,508 | `07eced375cec144d27c900241f3e339478dec958f92fddbc551f295c992038a3` |

**Whisper tiny Python snapshot** — `openai/whisper-tiny` @
`169d4a4341b33bc18d8881c4b69c2e104e1cc0af` (Apache-2.0 metadata):

| Artifact | Bytes | SHA-256 |
|---|---:|---|
| `added_tokens.json` | 34,604 | `9715fd2243b6f06a5858b5e32950d2853f73dd5bc201aafcf76f5082a2d8acd1` |
| `config.json` | 1,983 | `ffdccec4f3211f4c63310f2b7098f309fe70f3952cedc5e4d11e43f5b2379b98` |
| `generation_config.json` | 3,747 | `a5d5325911f16e74001a72fa13d6e208eee51548f994646de1f4b4cc8b35b512` |
| `merges.txt` | 493,869 | `2df2990a395e35e8dfbc7511e08c12d56018d8d04691e0133e5d63b21e154dc6` |
| `model.safetensors` | 151,061,672 | `7ebd0e69e78190ffe1438491fa05cc1f5c1aa3a4c4db3bc1723adbb551ea2395` |
| `normalizer.json` | 52,666 | `bf1c507dc8724ca9cf9903640dacfb69dae2f00edee4f21ceba106a7392f26dd` |
| `preprocessor_config.json` | 184,990 | `9b5cd03a36fbb8a627c64d98a5b5b126ead95a77720723944487311f0110b666` |
| `special_tokens_map.json` | 2,194 | `e67ae3a0aaa99abcd9f187138e12db1f65c16a14761c50ef10eef2c174a7a691` |
| `tokenizer.json` | 2,480,466 | `27fc476bfe7f17299480be2273fc0608e4d5a99aba2ab5dec5374b4482d1a566` |
| `tokenizer_config.json` | 282,683 | `2a4c4281cf9f51ac6ccc406fdc711a087afe6530f671fa7b80953edc498275ce` |
| `vocab.json` | 835,550 | `8f680bba319e01a653d2e8a5dbc17a9157179e0576e6ce74ce0c06356c6e24f9` |

Future Python admission must pass only the resolved local directory and complete
identity digest to loaders, set `local_files_only=True`,
`trust_remote_code=False`, and `use_safetensors=True`, and deny sockets at the
OS boundary. STT must parse bounded PCM WAV itself and pass in-memory samples;
it may not hand a pathname to an implicit `ffmpeg` subprocess. Caption, OCR,
and TTS remain disabled.

## Runtime contract for the next schema

1. `sema.toml` references one project-relative, non-symlink bundle manifest;
   repository IDs alone are insufficient.
2. Startup parses a strict bounded schema, rejects unknown/duplicate fields,
   validates full revisions and reviewed serializers/licenses, and opens every
   artifact without following links.
3. Exact size and SHA-256 are checked on retained descriptors before any model
   allocation. The backend receives only descriptor-bound snapshots or paths
   whose identity is revalidated at load.
4. Backend construction consumes capability-specific manifest entries. It may
   not consult `refs/main`, alternate repositories, mutable environment state,
   or a network downloader.
5. The in-process cache key is the complete model identity digest, not a repo
   string or the literal `project-config` label.
6. Journals record the non-secret identity digest, backend, capability,
   serialization, device, and load/warmup timings. They never record signed
   redirect URLs or credentials.
7. Local bundle loading requires `model.load`; it does not require
   `net.connect`. This check applies to text generation as well as embedding
   and multimodal construction. Remote providers retain their existing network
   policy.
8. Portable builds reject any configured native bundle before user code runs.
   Missing, corrupt, incompatible, unlicensed, or unsupported artifacts return
   typed errors and never select mocks or alternate models.
9. Python adapters receive local snapshot paths with `local_files_only=True`;
   datasets and model libraries must be prevented from opening sockets.
10. Admission requires an empty-HOME/cache offline smoke for every enabled
    backend plus exact output/error/resource and supported-platform evidence.
11. Provider precedence remains explicit: a registered capability provider may
    satisfy a call before native resolution. Once a native bundle binding is
    selected, any schema, integrity, license, platform, or load failure is
    definitive and may not degrade to a provider, mock, repository fallback,
    pickle file, or alternate tokenizer.
12. Every binding declares aggregate artifact, input, decoded-shape, and model
    allocation ceilings. In particular, embedding text is bounded before
    tokenization and image dimensions are bounded after decode, not only by
    compressed input bytes.

The compatibility boundary is deliberate. Existing direct local
`generate`/`tokenizer` paths may remain an explicitly labeled development mode,
but installer-generated production configuration uses the bundle manifest.
Repository-ID configuration without a bundle must fail typed when native model
selection is reached.

## Installer state and remaining gates

The v1 installer provides strict schema validation, full-commit HTTPS sources,
approved redirect hosts, byte/time/SHA limits, private staging, whole-generation
atomic publication, offline re-verification, existing-config preservation, and
atomic create-if-absent configuration. Installer-generated configuration points
only to the full-SHA content-addressed manifest. Runtime startup performs the
bounded schema/content-address check; exact artifact hashing, private snapshot,
and allocation are deferred until an authorized native selection, so an unused
bundle or winning provider does not consume model-sized I/O. Native generation,
simulation, tools, healing, code generation, and batch seams require
`model.load` but no `net.connect`. Pickle and cross-repository tokenizer
fallbacks have been removed. Fourteen installer adversarial test methods, 18
model-loader units, seven provider-boundary tests, three default and three
real-model bundle-config tests, 15 real-model config tests, and default plus
real-model all-target workspace checks pass. The offline E2E stages the exact
manifest-bound generation, installs it into a temporary project, and requires
the strict runtime output to match two deterministic CLI inferences.

Still required:

- crash-residue recovery for hidden stage/quarantine directories;
- a cumulative cache bound and explicit retention/rollback selector;
- Windows directory-handle/reparse-point parity; Unix installation is
  descriptor-relative from an identity-checked `O_NOFOLLOW` root and has
  deterministic root/parent substitution tests, while Windows currently
  refuses installation before filesystem mutation;
- Windows ACL/durability and real PowerShell/hosted execution;
- clean-machine offline inference, performance, and multi-platform evidence;
- complete license/provenance artifacts and redistribution approval.

`scripts/install.sh --with-models` remains fail-closed until those gates and all
enabled backend rows are complete.
