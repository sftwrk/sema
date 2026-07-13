# SDK multimodal bridge example

The checked-in default is an explicit, deterministic `fixture` profile. It
validates the exact image asset, executes every Sema-to-Python bridge call, and
writes then validates a real WAV container. This makes the release example
portable; it is bridge evidence, not evidence that an ML model is correct.

Run the portable release profile:

```bash
sema check examples/sdk-multimodal
SEMA_STRICT=1 sema run examples/sdk-multimodal
sema assure examples/sdk-multimodal --grade silver
```

To execute the development-only HuggingFace adapters, build the SDK environment
and select `real` explicitly:

```bash
scripts/build-sdk.sh
SEMA_PYTHON="$PWD/sdk/python/.venv/bin/python3" \
SEMA_SDK_MULTIMODAL_BACKEND=real \
SEMA_STRICT=1 sema run examples/sdk-multimodal
```

The real profile never falls back to fixture results. A missing interpreter,
package, model, or artifact is a typed bridge failure.
