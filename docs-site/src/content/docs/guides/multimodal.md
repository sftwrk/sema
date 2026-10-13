---
title: Multimodal
description: Treat images, audio, and files as first-class message parts in Sema — one composable Prompt that even a text-only model can see and hear.
---

Modern agents take more than text: an image alongside the prompt, an audio clip,
a file attachment. In Sema those are **first-class message parts**, built with
small verbs and composed into the same inspectable `Prompt` as your text. The
payoff is that a *plain text model* can still "see" and "hear" — the runtime
resolves each non-text part to text through on-device models — and a natively
multimodal model can take the parts directly. Same code, same seam.

This guide covers native multimodal messages and grounds them in the
[`sdk-multimodal`](/reference/examples-api/sdk-multimodal/) example, which drives
real small models behind clean Sema functions.

## The pieces

| Part | Builder | Resolves to (text model) |
|---|---|---|
| Text | a plain `str` | itself |
| Image | `image(path)` | a caption / description |
| Audio | `audio(path)` | a transcript |
| File | `attachment(path)` | its contents |
| A message | `message(role, parts)` | grouped role + parts |
| A prompt | `compose(messages)` | an inspectable `Prompt` |

## Building a multimodal message

`message(role, parts)` groups a role with a list of parts — strings for text,
plus `image`, `audio`, and `attachment` builders:

**Non-runnable sketch.** Multimodal deployment sketch, not runnable alone: clip.wav and scene.png must be real admitted assets; compose needs configured image/audio backends and generate needs a real generation backend. See the complete SDK project below.

```text
msgs = [
    message("system", ["You are a helpful assistant."]),
    message("user", ["What do you hear and see?", audio("clip.wav"), image("scene.png")]),
]
answer = generate(compose(msgs), 256)     # or the SDK's chat_mm(msgs)
```

`compose(messages)` returns a `Prompt` — so it is debuggable
([prompt templates](/neurosymbolic/simulate/) are the same type) — **resolving
every non-text modality to text through the config-registry seams**: audio → a
native Whisper transcript, image → a native caption, a file → its contents.

:::note
This is where the framework earns its keep: a plain text model can still hear and
see, because the runtime uses small on-device models to resolve modalities the
language model itself was never trained on. A natively-multimodal model instead
takes the parts directly at the provider boundary — the seam is the same.
:::

Because the composed value is a `Prompt`, you can inspect exactly what the model
will receive, including how each modality resolved:

**Non-runnable sketch.** Prompt-inspection sketch, not runnable alone: sys and msg are message values created by the enclosing application, with admitted media files and configured resolvers.

```text
composed = compose([sys, msg])
print(composed.debug)     # roles, resolved parts, token estimate, warnings
```

The [`ai-console`](/reference/examples-api/ai-console/) example composes a
full multimodal message and prints `composed.debug` so you can watch an image and
an audio clip fold into the same prompt.

## The SDK: capabilities as Sema functions

Rather than call the raw builders everywhere, `sdk-multimodal` exposes each
capability as a clean Sema function whose backend is chosen by the config/model
registry. The whole surface is ordinary Sema with declared effects:

**Named real-context fragment — not standalone.** Exact excerpt from [`sdk/sema/src/ai.sema`](https://github.com/Xpitfire/sema/blob/main/sdk/sema/src/ai.sema#L68-L90); use the containing project, not this block alone. The canonical module imports python and tools. These Python adapters require ffi.call plus their declared process/filesystem capabilities and actual installed dependencies; deterministic engine mode does not replace them.

```sema
pub def caption(image_path: str) -> str !{proc.run, fs.read, ffi.call}:
    sem "Describe an image in natural language"
    return python.call("sema_lang_sdk.vision", "caption", [image_path])

pub def vqa(image_path: str, question: str) -> str !{proc.run, fs.read, ffi.call}:
    sem "Answer a question about an image"
    return python.call("sema_lang_sdk.vision", "vqa", [image_path, question])

# ---- OCR -----------------------------------------------------------------

pub def ocr(image_path: str) -> str !{proc.run, fs.read, ffi.call}:
    sem "Extract text from an image (OCR)"
    return python.call("sema_lang_sdk.ocr", "read", [image_path])

# ---- speech --------------------------------------------------------------

pub def transcribe(audio_path: str) -> str !{proc.run, fs.read, ffi.call}:
    sem "Transcribe speech from an audio file to text (STT)"
    return python.call("sema_lang_sdk.stt", "transcribe", [audio_path])

pub def speak(text: str, out_path: str) -> str !{proc.run, fs.write, ffi.call}:
    sem "Synthesize speech audio from text (TTS); returns the output path"
    return python.call("sema_lang_sdk.tts", "speak", [text, out_path])
```

The installed native package is `sema_sdk`, and its maintained API is
`sema_sdk.ai` — not a copied `sdk_multimodal.ai` module. Before checking the
consumer, install the repository package with `sema add /absolute/path/to/sema/sdk/sema`
from `examples/sdk-multimodal`. The complete project below separately selects
a real SDK profile or an explicit fixture bridge; the latter does not exercise
real model inference. Its imports require both the installed package and the
project-owned `fixture_bridge` module:

**Named real-context fragment — not standalone.** Exact excerpt from [`examples/sdk-multimodal/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/sdk-multimodal/src/main.sema#L1-L36); use the containing project, not this block alone. Use the canonical admitted fixture profile; there is no automatic real-backend fallback. Fresh tree/VM corpus evidence and external prerequisites remain separate requirements.

```sema
from sema_sdk.ai import caption, vqa, ocr, transcribe, speak, speak_streaming, transcribe_streaming, chat_mm, voice_reply
from sdk_multimodal.fixture_bridge import profile, exercise
import python
import fs

assure silver

pub def main() -> dict[str, any] !{model.invoke, model.load, proc.run, fs.read, fs.write, ffi.call}:
    if profile() == "fixture":
        report = exercise("spoken.wav")
        ensure report.get("results") == ["a red outlined box beside the text HELLO SEMA", "HELLO SEMA", "red", "the quick brown fox jumps over the lazy dog"]
        ensure report.get("audio").get("frames") == 4000
        return {"profile": "fixture-bridge", "report": report}
    description = caption("text.png")
    text = ocr("text.png")
    answer = vqa("text.png", "what color is the box?")
    ensure len(description) > 0
    ensure len(text) > 0
    ensure len(answer) > 0
    ensure speak("the quick brown fox jumps over the lazy dog", "spoken.wav") == "spoken.wav"
    metadata = python.call("multimodal_bridge", "validate_audio", ["spoken.wav"])
    transcript = transcribe("spoken.wav")
    ensure len(transcript) > 0
    partials = transcribe_streaming("spoken.wav")
    ensure len(partials) > 0
    paths = speak_streaming("One sentence. Another sentence.", ".")
    ensure len(paths) == 2
    mut segment_audio: list = []
    for path in paths:
        segment_audio.append({"path": path, "audio": python.call("multimodal_bridge", "validate_audio", [path])})
    mm = chat_mm([message("user", [image("text.png"), audio("spoken.wav")])])
    ensure len(mm) > 0
    reply = voice_reply("spoken.wav", "reply.wav")
    ensure len(reply) > 0
    reply_metadata = python.call("multimodal_bridge", "validate_audio", ["reply.wav"])
    return {"profile": "real-sdk", "backend": profile(), "image_path": "text.png", "audio_path": "spoken.wav", "caption": description, "ocr": text, "vqa": answer, "transcript": transcript, "stream_segments": len(paths), "stream_audio": segment_audio, "native_transcript_segments": len(partials), "native_transcripts": partials, "multimodal_reply": mm, "voice_reply": reply, "reply_path": "reply.wav", "reply_audio": reply_metadata, "audio": metadata}
```

## Native, on-device backends

The `real-model` build provides native on-device backends for text generation (GGUF), embeddings (BERT), speech-to-text
(Whisper), image captioning (BLIP), OCR (TrOCR), and visual question answering
(moondream). Each is a config-registry seam — set `[models] <cap>` in `sema.toml`
to the actual supported local/model asset configuration and the `real-model`
build routes the corresponding native builtin. The Python-backed SDK functions
above remain FFI calls; this native configuration does not replace them.
The following registry entries are illustrative identifiers, not downloaded assets:

**Foreign/configuration example — not standalone Sema.** TOML configuration fragment, not executable Sema; merge into the named project configuration.

```toml
[models]
stt    = "whisper-tiny"
vision = "blip"
```

With that config, `compose` turns an audio clip into a transcript and an image
into a caption, both inline in the composed prompt, on-device. The one modality
still on the Python bridge is TTS (no small native model in the size band); the
SDK's `speak` remains available for it. See
[Packaging & Providers](/guides/packaging/) for the config layer and how to swap
a backend.

:::caution[Missing backends are not successful media processing]
Model/backend failures surface typed errors such as `SttError` and `VisionError`.
Inspect `prompt.debug` and use `SEMA_STRICT=1` when qualifying a configured
profile. A labelled unresolved part, where a recovery path permits one, is not
a transcript or caption and must not be reported as a successful inference.
:::

## Run and verify

From the `sema/` directory:

**Foreign/configuration example — not standalone Sema.** Shell command example, not standalone Sema; substitute project/run identifiers and satisfy the stated prerequisites before running.

```bash
# From the repository root; use the admitted Sema executable and Python interpreter.
# First install /absolute/path/to/sema/sdk/sema with sema add in examples/sdk-multimodal.
sema check examples/sdk-multimodal
SEMA_SDK_MULTIMODAL_BACKEND=fixture SEMA_STRICT=1 sema run examples/sdk-multimodal
```

Select `SEMA_SDK_MULTIMODAL_BACKEND=fixture` explicitly for the finite bridge
fixture. It admits the checked-in `text.png`, validates the bounded question/text
inputs, and writes/reads a real PCM WAV; that waveform is not speech and its
expected phrases are fixture data, not OCR/STT accuracy evidence. The fixture
requires the admitted Python interpreter and `multimodal_bridge.py`.

For `SEMA_SDK_MULTIMODAL_BACKEND=real`, install and qualify the canonical SDK
Python adapters, their licensed model assets and the native image/audio/text
backends used by composition and streaming. In particular, OCR/TTS dependencies
`easyocr`, `soundfile`, `torchvision`, `sacremoses` and the required speaker assets
need independent admission; the model-extra lock alone does not establish them.
Missing prerequisites are a blocked real run, never a fixture pass. Setting
`[engine] deterministic = true` does not mock `python.call` or supply these assets.

## Variations

- **Speech-to-speech.** Chain `transcribe` → `generate` → `speak` for a spoken
  round trip; the SDK's `voice_reply` wraps exactly this pipeline.
- **Override a modality backend.** Register a `@provides("ocr")` or
  `@provides("caption")` function to swap in your own model — see
  [Packaging & Providers](/guides/packaging/#custom-capability-providers).
- **Inspect before sending.** Read `composed.debug` in a `test` block to assert
  which parts resolved and how the token estimate came out.

## See also

- [sdk-multimodal example (generated)](/reference/examples-api/sdk-multimodal/)
- [simulate & Models](/neurosymbolic/simulate/) · [Packaging & Providers](/guides/packaging/)
- [Python Interop](/guides/python-interop/)
