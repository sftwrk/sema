# The Sema SDK

Sema does not ship blank. This is its standard AI library — written in Sema —
so a program has meaningful multimodal capability out of the box and can extend
or swap any part.

## Layout

- `sema/ai.sema` — the capability surface, in Sema: `chat`, `ask` (tool-using
  agent), `embed_text`, `similarity`, `caption`, `vqa`, `ocr`, `transcribe`,
  `speak`. Each is a clean native function; the backend comes from the config
  registry (§5.38/§5.43).
- `python/sema_lang_sdk/` — thin Python adapters binding small HuggingFace models
  (vision/OCR/STT/TTS) via the Python bridge (§5.44). We bind well-solved models
  rather than reimplement them; the Sema interface is what's native.
- `models.toml` — the curated default model set (small, laptop-runnable,
  hundreds-of-millions-of-params band), each capability swappable.

## Use it

```bash
scripts/get-models.sh                 # fetch the bundle + write sema.toml
cargo build --release -p sema-cli --features real-model
sema run examples/sdk-demo            # chat / similarity / tool-using agent
```

Text + embeddings run natively (candle). For vision/OCR/STT/TTS install the
extras (`pip install "transformers[torch]" pillow soundfile datasets`); those
models download on first use.

## What runs where (verified)

All capabilities have been run end-to-end through Sema (`examples/sdk-multimodal`),
on transformers 5.13 + torch 2.12 (Apple MPS):

| Capability | Backend | Verified output |
|---|---|---|
| `chat` / `ask` | candle GGUF via config registry or a `@provides` provider; else `ModelUnavailable` (deterministic only under `[engine] deterministic`) | agent answered "sunny in Berlin" |
| `embed_text` / `similarity` | built-in embedder (real one swaps via config) | cosine 0.516 |
| `caption`, Python | BLIP-base (HF) | "a diagram of the two-dimensional plane" |
| `caption(path)` **native** | candle BLIP-large (zero Python) | "there is a red square with a red rectangle on it" |
| `vqa` | BLIP-VQA | "what color is the box?" → **"red"** |
| `ocr` | EasyOCR | image → **"HELLO SEMA"** |
| `transcribe` (STT), Python | Whisper-tiny (HF) | audio → "a quick brown fox jumps over the lazy dog" |
| `transcribe(path)` **native** | candle Whisper (zero Python) | same, via the `transcribe` builtin + `[models] stt` |
| `speak` (TTS) | SpeechT5 + HiFi-GAN | text → real 16 kHz wav |

Build the SDK env once (`scripts/build-sdk.sh`), point a project's `sema.toml`
`[python] bin` at `sdk/python/.venv/bin/python3`, and run
`sema run examples/sdk-multimodal`. Models download on first use, then cache.

Note: `sema/ai.sema` is the source of truth; the examples vendor a copy (a
package manager will make the SDK a dependency).
