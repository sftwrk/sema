"""Vision adapter — small BLIP models (caption + VQA) behind the Sema SDK
interface, using the direct model API (stable across transformers versions).
Requires the SDK models extra (see sdk/models.toml)."""
from functools import lru_cache

_CAPTION_MODEL = "Salesforce/blip-image-captioning-base"  # ~250M params
_VQA_MODEL = "Salesforce/blip-vqa-base"


@lru_cache(maxsize=1)
def _caption():
    from transformers import BlipProcessor, BlipForConditionalGeneration
    return BlipProcessor.from_pretrained(_CAPTION_MODEL), BlipForConditionalGeneration.from_pretrained(_CAPTION_MODEL).eval()


@lru_cache(maxsize=1)
def _vqa():
    from transformers import BlipProcessor, BlipForQuestionAnswering
    return BlipProcessor.from_pretrained(_VQA_MODEL), BlipForQuestionAnswering.from_pretrained(_VQA_MODEL).eval()


def caption(image_path: str) -> str:
    from PIL import Image
    proc, model = _caption()
    image = Image.open(image_path).convert("RGB")
    inputs = proc(images=image, return_tensors="pt")
    ids = model.generate(**inputs, max_new_tokens=40)
    return proc.batch_decode(ids, skip_special_tokens=True)[0].strip()


def vqa(image_path: str, question: str) -> str:
    from PIL import Image
    proc, model = _vqa()
    image = Image.open(image_path).convert("RGB")
    inputs = proc(images=image, text=question, return_tensors="pt")
    ids = model.generate(**inputs, max_new_tokens=20)
    return proc.batch_decode(ids, skip_special_tokens=True)[0].strip()
