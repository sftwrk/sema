from __future__ import annotations

import argparse
import hashlib
import json
import tempfile
import tomllib
import urllib.request
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[2]


def fetch(config_path: str) -> dict[str, object]:
    config_file = (PROJECT_ROOT / config_path).resolve()
    if not config_file.is_relative_to(PROJECT_ROOT):
        raise ValueError("InsulinFetchInvalid: config is outside project")
    artifact = tomllib.loads(config_file.read_text())["artifact"]
    target = (PROJECT_ROOT / artifact["path"]).resolve()
    if not target.is_relative_to((PROJECT_ROOT / ".sema/cache/references").resolve()):
        raise ValueError("InsulinFetchInvalid: target is outside reference cache")
    target.parent.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256()
    size = 0
    with urllib.request.urlopen(artifact["url"], timeout=120) as response:
        with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as temporary:
            temporary_path = Path(temporary.name)
            while chunk := response.read(1_048_576):
                size += len(chunk)
                if size > int(artifact["max_bytes"]):
                    temporary_path.unlink(missing_ok=True)
                    raise ValueError("ResourceLimit: insulin article exceeds artifact contract")
                digest.update(chunk)
                temporary.write(chunk)
    if size != int(artifact["bytes"]) or digest.hexdigest() != artifact["sha256"]:
        temporary_path.unlink(missing_ok=True)
        raise ValueError("InsulinArtifactInvalid: downloaded source identity differs")
    temporary_path.replace(target)
    return {"schema": "sema.insulin-artifact/v1", "path": str(target), "bytes": size, "sha256": digest.hexdigest()}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Fetch the pinned human-insulin thermodynamics source")
    parser.add_argument("--config", default="insulin.toml")
    print(json.dumps(fetch(parser.parse_args().config), sort_keys=True))
