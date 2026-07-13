from __future__ import annotations

import re
from typing import Any

# Matches runs of whitespace so titles collapse to single-space display text.
SPACE_RE = re.compile(r"\s+")
# Matches simple alphabetic word tokens with an optional apostrophe segment.
WORD_RE = re.compile(r"[A-Za-z]+(?:'[A-Za-z]+)?")
# Matches common Spanish function words used only as lightweight locale clues.
SPANISH_HINT_RE = re.compile(
    r"\b(el|la|los|las|que|para|con|sin|usted|gracias)\b",
    re.IGNORECASE,
)
# Matches URL-like substrings for bridge-level feature extraction.
URL_RE = re.compile(r"https?://\S+")


def normalize_title(raw: str) -> str:
    normalized = SPACE_RE.sub(" ", raw).strip()
    return normalized or "Untitled"


def extract_text_features(doc: dict[str, Any]) -> dict[str, Any]:
    title = normalize_title(str(doc["title"]))
    body = str(doc["body"])
    words = WORD_RE.findall(body)
    return {
        "normalized_title": title,
        "token_count": len(words),
        "spanish_hint_count": len(SPANISH_HINT_RE.findall(body)),
        "url_count": len(URL_RE.findall(body)),
    }
