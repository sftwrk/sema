"""Speech-to-text adapter — Whisper-tiny behind the Sema SDK interface.
Requires `pip install "transformers[torch]"` (see sdk/models.toml)."""
from functools import lru_cache

_STT_MODEL = "openai/whisper-tiny"  # ~39M params


@lru_cache(maxsize=1)
def _pipe():
    from transformers import pipeline
    return pipeline("automatic-speech-recognition", model=_STT_MODEL)


def transcribe(audio_path: str) -> str:
    return _pipe()(audio_path).get("text", "").strip()
