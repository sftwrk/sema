"""OCR adapter — EasyOCR (CRAFT detector + CRNN recognizer) behind the Sema SDK
interface. Self-contained and robust across environments; small CPU-friendly
models downloaded on first use. Requires `pip install easyocr` (SDK models extra)."""
from functools import lru_cache


@lru_cache(maxsize=1)
def _reader():
    import easyocr
    return easyocr.Reader(["en"], gpu=False, verbose=False)


def read(image_path: str) -> str:
    lines = _reader().readtext(image_path, detail=0, paragraph=True)
    return " ".join(lines).strip()
