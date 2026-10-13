# `sema-lang-sdk` candidate

This proprietary, `UNLICENSED` package contains Python adapters used by Sema's
multimodal bridge. It is a release candidate, not permission to redistribute or
publish the package or any model weights.

The `models` extra pins only the dependency versions observed in the Python
3.12.12 evidence environment. OCR and TTS remain unverified capabilities;
`torchvision`, `soundfile`, `sacremoses`, and `easyocr` are deliberately absent
until their runtime behavior and model licenses are qualified.

The official PyPI JSON endpoint returned 404 for `sema-lang-sdk` on 2026-07-11.
That point-in-time result does not reserve the name. Release remains blocked
until the owner reserves it and configures a Trusted Publisher.

The canonical Sema interface is the local `sema_sdk` 0.1.0 package at `sdk/sema/src/ai.sema`, installed with `sema add /absolute/repo/sdk/sema`. `scripts/build-sdk.sh --models` uses uv0.9.17 and CPython3.12.12 to synchronize the lock; no ad hoc pip upgrades or model qualification are implied. SpeechT5 requires the genuine CMU-Arctic speaker dataset and propagates missing-asset errors; it never fabricates a random speaker embedding. `sdk/python/tests/test_tts.py` exercises this fail-closed boundary using mocked dependency failures, not model inference evidence.
