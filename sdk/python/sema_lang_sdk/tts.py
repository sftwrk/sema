"""Text-to-speech adapter — SpeechT5 (+ HiFi-GAN vocoder) behind the Sema SDK
interface, using the direct model API with a speaker embedding. Requires the SDK
locked model dependencies plus separately qualified soundfile and speaker assets."""
from functools import lru_cache

_TTS_MODEL = "microsoft/speecht5_tts"        # ~140M params
_VOCODER = "microsoft/speecht5_hifigan"


@lru_cache(maxsize=1)
def _model():
    import torch
    from transformers import SpeechT5Processor, SpeechT5ForTextToSpeech, SpeechT5HifiGan
    proc = SpeechT5Processor.from_pretrained(_TTS_MODEL)
    model = SpeechT5ForTextToSpeech.from_pretrained(_TTS_MODEL).eval()
    vocoder = SpeechT5HifiGan.from_pretrained(_VOCODER).eval()
    speaker = _speaker_embedding(torch)
    return proc, model, vocoder, speaker


def _speaker_embedding(torch):
    # Genuine speaker data is required; unavailable assets fail closed.
    from datasets import load_dataset
    dataset = load_dataset("Matthijs/cmu-arctic-xvectors", split="validation")
    return torch.tensor(dataset[7306]["xvector"]).unsqueeze(0)


def speak(text: str, out_path: str) -> str:
    import soundfile as sf
    proc, model, vocoder, speaker = _model()
    inputs = proc(text=text, return_tensors="pt")
    speech = model.generate_speech(inputs["input_ids"], speaker, vocoder=vocoder)
    sf.write(out_path, speech.numpy(), 16000)
    return out_path
