from __future__ import annotations

import hashlib
import json
import tempfile
import tomllib
import urllib.request
from pathlib import Path
from typing import Any

PROJECT_ROOT = Path(__file__).resolve().parents[2]


def sha256_file(path: Path, max_bytes: int) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > max_bytes:
                raise ValueError("ResourceLimit: MACE-OFF artifact exceeds contract")
            digest.update(chunk)
    return digest.hexdigest(), size


def artifact_path(record: dict[str, Any]) -> Path:
    path = (PROJECT_ROOT / record["cache_path"]).resolve()
    if not path.is_relative_to((PROJECT_ROOT / ".sema/cache").resolve()):
        raise ValueError("MaceOffInputInvalid: cache path is outside project cache")
    return path


def fetch_artifact(record: dict[str, Any]) -> dict[str, str | int]:
    path = artifact_path(record)
    expected_size = int(record["bytes"])
    max_bytes = int(record.get("max_bytes", expected_size))
    if path.is_file():
        digest, size = sha256_file(path, max_bytes)
        if digest == record["sha256"] and size == expected_size:
            return {"path": str(path), "sha256": digest, "bytes": size, "state": "verified_cached"}
        raise RuntimeError("MaceOffArtifactMismatch: cached artifact differs from manifest")

    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = None
    digest = hashlib.sha256()
    size = 0
    try:
        with urllib.request.urlopen(record["url"], timeout=120) as response:
            with tempfile.NamedTemporaryFile(mode="wb", dir=path.parent, prefix=f".{path.name}-", suffix=".tmp", delete=False) as output:
                temporary = Path(output.name)
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > max_bytes:
                        raise ValueError("ResourceLimit: MACE-OFF artifact exceeds contract")
                    digest.update(chunk)
                    output.write(chunk)
        if digest.hexdigest() != record["sha256"] or size != expected_size:
            raise RuntimeError("MaceOffArtifactMismatch: downloaded artifact differs from manifest")
        assert temporary is not None
        temporary.replace(path)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return {"path": str(path), "sha256": digest.hexdigest(), "bytes": size, "state": "downloaded_verified"}


def fetch(config_path: str = "mace_off.toml") -> dict[str, Any]:
    path = (PROJECT_ROOT / config_path).resolve()
    if not path.is_relative_to(PROJECT_ROOT) or not path.is_file():
        raise ValueError("MaceOffInputInvalid: manifest is outside project")
    config = tomllib.loads(path.read_text())
    if config["schema"] != "sema.mace-off-profile/v1" or config["checkpoint_license"] != "Academic Software License":
        raise ValueError("MaceOffInputInvalid: unsupported profile or license")
    records = [*config["models"], config["dataset"]]
    return {"schema": config["schema"], "artifacts": [fetch_artifact(record) for record in records]}


if __name__ == "__main__":
    print(json.dumps(fetch(), sort_keys=True))
