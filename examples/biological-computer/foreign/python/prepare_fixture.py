from __future__ import annotations

import hashlib
import json
import tomllib
import urllib.request
from pathlib import Path


PROJECT_ROOT = Path(__file__).resolve().parents[2]
CONFIG_PATH = PROJECT_ROOT / "benchmark.toml"


def prepare_fixture() -> Path:
    config = tomllib.loads(CONFIG_PATH.read_text(encoding="utf-8"))
    source = config["input"]
    limit = int(config["limits"]["max_input_bytes"])
    request = urllib.request.Request(
        source["url"], headers={"User-Agent": "sema-biological-computer/0.1"}
    )
    with urllib.request.urlopen(request, timeout=30) as response:
        payload = response.read(limit + 1)
    if len(payload) > limit:
        raise ValueError(f"fixture exceeds {limit} bytes")
    if len(payload) != int(source["bytes"]):
        raise ValueError(f"fixture size mismatch: expected {source['bytes']}, got {len(payload)}")
    digest = hashlib.sha256(payload).hexdigest()
    if digest != source["sha256"]:
        raise ValueError(f"fixture SHA-256 mismatch: expected {source['sha256']}, got {digest}")

    cache_dir = PROJECT_ROOT / ".sema" / "cache" / "inputs"
    cache_dir.mkdir(parents=True, exist_ok=True)
    target = cache_dir / f"{digest}.pdb"
    temporary = target.with_suffix(".tmp")
    temporary.write_bytes(payload)
    temporary.replace(target)
    manifest = {
        "schema": "sema.input-artifact/v1",
        "path": str(target),
        "bytes": len(payload),
        "sha256": digest,
        "source_url": source["url"],
        "upstream_revision": source["upstream_revision"],
        "redistribution": source["redistribution"],
    }
    target.with_suffix(".json").write_text(
        json.dumps(manifest, sort_keys=True, indent=2) + "\n", encoding="utf-8"
    )
    return target


if __name__ == "__main__":
    print(prepare_fixture())
