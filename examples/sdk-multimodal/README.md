# SDK multimodal consumer

The maintained API is `sema_sdk.ai`, native package `sema_sdk` version `0.1.0`. Install it with the existing package manager before checking or running this consumer:

```bash
(cd examples/sdk-multimodal && sema add "$OLDPWD/sdk/sema")
sema check examples/sdk-multimodal --strict
SEMA_SDK_MULTIMODAL_BACKEND=fixture SEMA_STRICT=1 sema run examples/sdk-multimodal
SEMA_SDK_MULTIMODAL_BACKEND=fixture SEMA_STRICT=1 sema assure examples/sdk-multimodal --grade silver
```

Use an admitted Python interpreter via `[python] bin` or `SEMA_PYTHON`. Fresh release roots admit `src/main.sema`, `src/fixture_bridge.sema`, `sema.toml`, `multimodal_bridge.py`, and `text.png`, and install the separately admitted canonical SDK; generated `.sema` state is never copied.

The default fixture bridge validates the checked-in image digest and bounded VQA/TTS inputs, then writes and reads an actual 16kHz mono PCM16 WAV with 4,000 alternating samples. This waveform is not speech. Exact phrase assertions apply only to this explicit fixture profile. Sema and Python negatives reject changed questions/text, missing images/audio and corrupt WAV without turning caught assertion failures into success. Run the bridge unit tests with the managed interpreter and fixture environment selected.

`SEMA_SDK_MULTIMODAL_BACKEND=real` instead calls the canonical SDK and never falls back. `scripts/build-sdk.sh --models` provisions only locked declared model dependencies, not all real capability prerequisites. OCR/TTS packages easyocr, soundfile, torchvision and sacremoses are unverified and intentionally absent from the lock. Qualify those packages/licenses and genuine HF assets, including the CMU-Arctic speaker dataset, before admitting the real lane. Configure genuine text, native caption and native STT/Whisper models/providers for multimodal composition and streaming; installing Python adapters alone does not supply them.

Real outputs are checked for nonempty inference, actual output paths and valid WAV/container metadata, never for fixture phrases. Preserve selected backend/model/provider and source/asset identities with the external acceptance report. These checks are invocation evidence, not OCR/VQA/STT/TTS accuracy certification. Missing prerequisites mean BLOCKED/INCOMPLETE, never fixture PASS.
