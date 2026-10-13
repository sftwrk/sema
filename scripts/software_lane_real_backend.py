"""Source-bound offline real embedding provider for the SDK software consumer.

Uses the supported transformers BERT model API, not a hash/random embedding.
Media providers reuse the installed canonical Sema SDK adapters separately.
"""
from functools import lru_cache

EMBED_MODEL = 'sentence-transformers/all-MiniLM-L6-v2'


@lru_cache(maxsize=1)
def _embedding_model():
    from transformers import AutoModel, AutoTokenizer
    tokenizer = AutoTokenizer.from_pretrained(EMBED_MODEL, local_files_only=True)
    model = AutoModel.from_pretrained(EMBED_MODEL, local_files_only=True).eval()
    return tokenizer, model


def embed(text: str) -> list[float]:
    import torch
    if not isinstance(text, str) or not text or len(text.encode('utf-8')) > 1024 * 1024:
        raise ValueError('embedding requires bounded nonempty UTF-8 text')
    tokenizer, model = _embedding_model()
    tokens = tokenizer(text, return_tensors='pt', truncation=False)
    if tokens['input_ids'].shape[-1] > model.config.max_position_embeddings:
        raise ValueError('input exceeds the actual embedding model context; no silent truncation')
    with torch.inference_mode():
        hidden = model(**tokens).last_hidden_state
        mask = tokens['attention_mask'].unsqueeze(-1).to(hidden.dtype)
        pooled = (hidden * mask).sum(dim=1) / mask.sum(dim=1).clamp_min(1)
        normalized = torch.nn.functional.normalize(pooled, p=2, dim=1)
    result = normalized[0].tolist()
    if len(result) != 384 or not all(__import__('math').isfinite(value) for value in result):
        raise ValueError('actual MiniLM forward returned invalid dimensions or nonfinite content')
    return result
