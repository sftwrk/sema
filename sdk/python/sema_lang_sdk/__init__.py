"""Sema SDK Python adapters — thin bindings to small HuggingFace models that
back the Sema `sdk/sema/src/ai.sema` capabilities via the `python.call` bridge
(LANGUAGE §5.44). We bind well-solved models rather than reimplement them; the
Sema-side interface is what's native. See sdk/models.toml for the model set and
the required extras."""

__all__ = ["vision", "ocr", "stt", "tts"]
