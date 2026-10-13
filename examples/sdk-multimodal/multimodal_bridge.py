"""Explicit portable fixture and fail-closed real SDK bridge profiles."""

from importlib import import_module
from io import BytesIO
import os
from pathlib import Path
import struct
import wave

_BACKEND_ENV = "SEMA_SDK_MULTIMODAL_BACKEND"
_FIXTURE_IMAGE_SHA256 = "bfd8c3f86247f0d1a03db98b2167ee41476fb6e490a3f125f19c5e214c18e3d0"
_FIXTURE_TEXT = "the quick brown fox jumps over the lazy dog"


def profile() -> str:
    backend = os.environ.get(_BACKEND_ENV, "fixture")
    if backend not in {"fixture", "real"}:
        raise ValueError(f"{_BACKEND_ENV} must be fixture or real, got {backend!r}")
    return backend


def _real(capability: str):
    return import_module(f"sema_lang_sdk.{capability}")


def _fixture_image(image_path: str) -> None:
    from hashlib import sha256

    digest = sha256(Path(image_path).read_bytes()).hexdigest()
    if digest != _FIXTURE_IMAGE_SHA256:
        raise ValueError(f"fixture image digest mismatch: {digest}")


def _fixture_wave() -> bytes:
    stream = BytesIO()
    frames = struct.pack("<4000h", *([1200, -1200] * 2000))
    with wave.open(stream, "wb") as audio:
        audio.setparams((1, 2, 16000, 4000, "NONE", "not compressed"))
        audio.writeframes(frames)
    return stream.getvalue()


def caption(image_path: str) -> str:
    if profile() == "real":
        return _real("vision").caption(image_path)
    _fixture_image(image_path)
    return "a red outlined box beside the text HELLO SEMA"


def vqa(image_path: str, question: str) -> str:
    if profile() == "real":
        return _real("vision").vqa(image_path, question)
    _fixture_image(image_path)
    if question.strip().lower() != "what color is the box?":
        raise ValueError("fixture VQA accepts only: what color is the box?")
    return "red"


def ocr(image_path: str) -> str:
    if profile() == "real":
        return _real("ocr").read(image_path)
    _fixture_image(image_path)
    return "HELLO SEMA"


def speak(text: str, out_path: str) -> str:
    if profile() == "real":
        return _real("tts").speak(text, out_path)
    if text != _FIXTURE_TEXT:
        raise ValueError(f"fixture TTS accepts only: {_FIXTURE_TEXT}")
    Path(out_path).write_bytes(_fixture_wave())
    return out_path


def transcribe(audio_path: str) -> str:
    if profile() == "real":
        return _real("stt").transcribe(audio_path)
    if Path(audio_path).read_bytes() != _fixture_wave():
        raise ValueError("fixture audio does not match the deterministic TTS output")
    return _FIXTURE_TEXT


def validate_audio(audio_path: str) -> dict:
    with wave.open(audio_path, "rb") as audio:
        metadata = {"channels": audio.getnchannels(), "sample_width": audio.getsampwidth(), "sample_rate": audio.getframerate(), "frames": audio.getnframes()}
        frames = audio.readframes(audio.getnframes())
    if metadata["channels"] != 1 or metadata["sample_width"] != 2 or metadata["sample_rate"] != 16000 or metadata["frames"] <= 0:
        raise ValueError("expected nonempty mono PCM16 16kHz WAV")
    if profile() == "fixture":
        if metadata["frames"] != 4000 or frames != struct.pack("<4000h", *([1200, -1200] * 2000)):
            raise ValueError("fixture frame mismatch")
    return metadata
