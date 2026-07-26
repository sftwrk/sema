from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path

PROJECT_ROOT = Path(__file__).resolve().parents[2]
DEFAULT_OUTPUT = PROJECT_ROOT / "runs/portable/phase9-manifest.json"
SCHEMA = "sema.phase9-portability-manifest/v1"


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def confined(relative_path: str) -> Path:
    candidate = (PROJECT_ROOT / relative_path).resolve()
    candidate.relative_to(PROJECT_ROOT)
    if not candidate.is_file():
        raise FileNotFoundError(f"Phase9ManifestInputMissing: {relative_path}")
    return candidate


def active_paths(run_id: str) -> list[str]:
    paths = [
        "foreign/python/phase9_manifest.py",
        "foreign/python/portable_backend.py",
        "foreign/python/portable_oracle.py",
        "portable.toml",
        "runs/mesoscopic/phase8-sema.json",
        "runs/portable/direct-phase9.json",
        "runs/portable/sema-phase9.json",
        "runs/portable/phase9-sema-runner/foreign/python/portable_backend.py",
        "runs/portable/phase9-sema-runner/sema.toml",
        "runs/portable/phase9-sema-runner/src/main.sema",
        "sema.toml",
        "src/main.sema",
        "src/live.sema",
        "src/portable.sema",
    ]
    for evidence in ("direct-phase9.evidence", "sema-phase9.evidence"):
        directory = confined(f"runs/portable/{evidence}/worker-0-final.json").parent
        paths.extend(path.relative_to(PROJECT_ROOT).as_posix() for path in sorted(directory.iterdir()) if path.is_file())
    run_root = f".sema/runs/{run_id}"
    paths.extend(f"{run_root}/{name}" for name in ("completion.json", "journal.jsonl", "manifest.json"))
    return sorted(set(paths))


def write_manifest(run_id: str, output_path: Path) -> dict[str, object]:
    artifacts = {relative: sha256_file(confined(relative)) for relative in active_paths(run_id)}
    manifest: dict[str, object] = {
        "schema": SCHEMA,
        "current_run_id": run_id,
        "artifacts": artifacts,
    }
    canonical = json.dumps(manifest, sort_keys=True, separators=(",", ":")).encode()
    manifest["manifest_sha256"] = hashlib.sha256(canonical).hexdigest()
    payload = json.dumps(manifest, sort_keys=True, indent=2).encode() + b"\n"
    output = output_path.resolve()
    output.relative_to(PROJECT_ROOT)
    output.parent.mkdir(parents=True, exist_ok=True)
    temporary = output.with_suffix(output.suffix + ".tmp")
    temporary.write_bytes(payload)
    temporary.replace(output)
    return manifest


def main() -> None:
    parser = argparse.ArgumentParser(description="Bind active Phase 9 evidence to a completed default Sema run")
    parser.add_argument("--run-id", required=True)
    parser.add_argument("--output", default=str(DEFAULT_OUTPUT))
    arguments = parser.parse_args()
    manifest = write_manifest(arguments.run_id, Path(arguments.output))
    print(json.dumps({"current_run_id": manifest["current_run_id"], "manifest_sha256": manifest["manifest_sha256"]}, sort_keys=True))


if __name__ == "__main__":
    main()
