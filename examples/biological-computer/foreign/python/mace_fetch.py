from __future__ import annotations

import hashlib
import json
import tempfile
import urllib.request
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[2]
CHECKPOINT_URL = "https://github.com/ACEsuit/mace-mp/releases/download/mace_mp_0/2023-12-10-mace-128-L0_energy_epoch-249.model"
CHECKPOINT_SHA256 = "2ddb079cee0e131eaaf6912ba581b394551ead283e95c99cfe78c605d10b5736"
CHECKPOINT_BYTES_MAX = 64 * 1024 * 1024
CHECKPOINT_PATH = PROJECT_ROOT / ".sema/cache/models/mace-mp-0a-small.model"


def sha256_file(path: Path) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as stream:
        while chunk := stream.read(1024 * 1024):
            size += len(chunk)
            if size > CHECKPOINT_BYTES_MAX:
                raise ValueError("ResourceLimit: MACE checkpoint exceeds artifact contract")
            digest.update(chunk)
    return digest.hexdigest(), size


def fetch() -> dict[str, str | int]:
    if CHECKPOINT_PATH.is_file():
        digest, size = sha256_file(CHECKPOINT_PATH)
        if digest == CHECKPOINT_SHA256:
            return {
                "schema": "sema.mace-checkpoint/v1",
                "url": CHECKPOINT_URL,
                "path": str(CHECKPOINT_PATH),
                "bytes": size,
                "sha256": digest,
                "state": "verified_cached",
            }
        raise RuntimeError("MaceCheckpointMismatch: cached checkpoint SHA-256 differs")

    CHECKPOINT_PATH.parent.mkdir(parents=True, exist_ok=True)
    digest = hashlib.sha256()
    size = 0
    temporary = None
    try:
        with urllib.request.urlopen(CHECKPOINT_URL, timeout=120) as response:
            declared_size = int(response.headers.get("Content-Length", 0))
            if declared_size > CHECKPOINT_BYTES_MAX:
                raise ValueError("ResourceLimit: declared MACE checkpoint size exceeds contract")
            with tempfile.NamedTemporaryFile(
                mode="wb",
                dir=CHECKPOINT_PATH.parent,
                prefix=".mace-mp-0a-",
                suffix=".tmp",
                delete=False,
            ) as output:
                temporary = Path(output.name)
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > CHECKPOINT_BYTES_MAX:
                        raise ValueError("ResourceLimit: MACE checkpoint exceeds artifact contract")
                    digest.update(chunk)
                    output.write(chunk)
        if digest.hexdigest() != CHECKPOINT_SHA256:
            raise RuntimeError("MaceCheckpointMismatch: downloaded SHA-256 differs")
        assert temporary is not None
        temporary.replace(CHECKPOINT_PATH)
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)
    return {
        "schema": "sema.mace-checkpoint/v1",
        "url": CHECKPOINT_URL,
        "path": str(CHECKPOINT_PATH),
        "bytes": size,
        "sha256": digest.hexdigest(),
        "state": "downloaded_verified",
    }


if __name__ == "__main__":
    print(json.dumps(fetch(), sort_keys=True))
