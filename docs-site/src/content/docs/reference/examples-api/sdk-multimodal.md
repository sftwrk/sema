---
title: "sdk-multimodal"
description: "Fixture bridge. Explicit consumer/numerical evidence, not external production qualification."
sidebar:
  order: 46
---

> Fixture bridge. Explicit consumer/numerical evidence, not external production qualification.

Classification: **example**. Required assurance: **silver**. These are requirements, not a claim of passing evidence.

The [canonical release manifest](https://github.com/Xpitfire/sema/blob/main/scripts/examples-manifest.json) owns admitted source/data, profile environment, package bootstrap and behavioral validators. Portable consumer evidence does not certify real models, clinical decisions, hardware or qualified performance.

Read the maintained [project README and prerequisites](https://github.com/Xpitfire/sema/blob/main/examples/sdk-multimodal/README.md) before running.

## Profiles and prerequisites

- **fixture-bridge**: lane `portable`, expected `success`; program arguments `[]`.
  Explicit profile environment: `{"SEMA_SDK_MULTIMODAL_BACKEND":"fixture","SEMA_DEBUG_SOURCE":"1","SEMA_STRICT":"1"}`.

## Source preview

Named real-context fragment: [`examples/sdk-multimodal/src/main.sema`](https://github.com/Xpitfire/sema/blob/main/examples/sdk-multimodal/src/main.sema), lines 1–80 of 89. This bounded preview is not a standalone runnable program. Run the admitted whole project; do not paste an excerpt as a demo.

```text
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

test "selected profile exercises actual bridge assets":
    report = main()
    if profile() == "fixture":
        ensure report.get("profile") == "fixture-bridge"
        ensure report.get("report").get("audio").get("frames") == 4000
    else:
        ensure report.get("profile") == "real-sdk"
        ensure len(report.get("transcript")) > 0

test "fixture rejects missing image through actual bridge":
    if profile() == "fixture":
        mut rejected = false
        expect bridge_value = python.call("multimodal_bridge", "caption", ["absent-image.png"]):
            pass
        except PythonError:
            rejected = true
        ensure rejected

test "fixture rejects changed question through actual bridge":
    if profile() == "fixture":
        mut rejected = false
        expect bridge_value = python.call("multimodal_bridge", "vqa", ["text.png", "what shape is shown?"]):
            pass
        except PythonError:
            rejected = true
        ensure rejected

test "fixture rejects changed speech text without writing audio":
    if profile() == "fixture":
        mut rejected = false
        expect bridge_value = python.call("multimodal_bridge", "speak", ["different text", "forbidden.wav"]):
            pass
        except PythonError:
            rejected = true
        ensure rejected
        ensure not fs.exists("forbidden.wav")

test "fixture rejects missing and corrupted WAV through actual bridge":
    if profile() == "fixture":
        mut missing_rejected = false
        expect bridge_value = python.call("multimodal_bridge", "transcribe", ["absent-audio.wav"]):
            pass
        except PythonError:
```

The complete [source tree](https://github.com/Xpitfire/sema/tree/main/examples/sdk-multimodal) contains 2 admitted source files and 3 admitted data files. No source or data is silently treated as optional.

## Reflected module inventory

Generation reflects every admitted project with the current compiler and fails if reflection fails. The gallery is deliberately bounded; read complete declarations in the linked source, and native signatures in the shared [native API](/reference/native-api/native-builtins/).

- `fixture_bridge`
- `main`
- `native-agent`
- `native-binary`
- `native-clock`
- `native-code`
- `native-config`
- `native-crypto`
- `native-csv`
- `native-db`
- `native-env`
- `native-event`
- `native-fs`
- `native-http`
- `native-io`
- `native-json`
- `native-log`
- `native-mcp`
- `native-memory`
- `native-net`
- `native-observe`
- `native-package`
- `native-path`
- `native-physics`
- `native-proc`
- `native-protocol`
- `native-receiver-bytes`
- `native-receiver-code`
- `native-receiver-dict`
- `native-receiver-list`
- `native-receiver-model`
- `native-receiver-physics-field`
- `native-receiver-physics-group`
- `native-receiver-physics-network`
- `native-receiver-physics-particles`
- `native-receiver-quantity`
- `native-receiver-signal`
- `native-receiver-str`
- `native-receiver-structtype`
- `native-receiver-task`
- `native-receiver-tensor`
- `native-semantic`
- `native-simulation`
- `native-skills`
- `native-sql`
- `native-stream`
- `native-toml`
- `native-tools`
- `native-truth`
- `native-ui`
- `native-yaml`
