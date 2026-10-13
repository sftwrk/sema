"""OCR adapter — EasyOCR (CRAFT detector + CRNN recognizer) behind the Sema SDK
interface. Self-contained and robust across environments; small CPU-friendly
models must be provisioned in the admitted EasyOCR cache before use.
Requires `pip install easyocr` (SDK models extra); inference never downloads assets."""
from functools import lru_cache


@lru_cache(maxsize=1)
def _reader():
    import easyocr
    return easyocr.Reader(["en"], gpu=False, verbose=False, download_enabled=False)


def read(image_path: str) -> str:
    lines = _reader().readtext(image_path, detail=0, paragraph=True)
    return " ".join(lines).strip()
