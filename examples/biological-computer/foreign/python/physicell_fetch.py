from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import urllib.request
from pathlib import Path
from typing import Any

PROJECT_ROOT = Path(__file__).resolve().parents[2]


class PhysiCellFetchError(RuntimeError):
    """Base error for the pinned PhysiCell asset contract."""


class PhysiCellAssetMissing(PhysiCellFetchError):
    pass


class PhysiCellAssetCorrupt(PhysiCellFetchError):
    pass


class PhysiCellWrongArchitecture(PhysiCellFetchError):
    pass


class PhysiCellProvenanceMismatch(PhysiCellFetchError):
    pass


def canonical_json(value: Any) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def sha256_bytes(payload: bytes) -> str:
    return hashlib.sha256(payload).hexdigest()


def atomic_write(path: Path, payload: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary_name = tempfile.mkstemp(dir=path.parent, prefix=f".{path.name}-")
    temporary = Path(temporary_name)
    try:
        with os.fdopen(descriptor, "wb") as stream:
            stream.write(payload)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def load_config(config_path: str) -> tuple[dict[str, Any], Path]:
    path = Path(config_path)
    if not path.is_absolute():
        path = PROJECT_ROOT / path
    path = path.resolve()
    if not path.is_relative_to(PROJECT_ROOT):
        raise PhysiCellFetchError("PhysiCellConfigInvalid: config must stay inside the project")
    try:
        payload = path.read_bytes()
    except FileNotFoundError as error:
        raise PhysiCellAssetMissing(f"PhysiCellAssetMissing: {path}") from error
    return tomllib.loads(payload.decode()), path


def confined_cache(config: dict[str, Any]) -> Path:
    cache = (PROJECT_ROOT / config["cache"]["directory"]).resolve()
    if not cache.is_relative_to(PROJECT_ROOT):
        raise PhysiCellFetchError("PhysiCellConfigInvalid: cache must stay inside the project")
    return cache


def digest_file(path: Path, maximum_bytes: int) -> tuple[str, int]:
    digest = hashlib.sha256()
    size = 0
    try:
        with path.open("rb") as stream:
            while chunk := stream.read(1024 * 1024):
                size += len(chunk)
                if size > maximum_bytes:
                    raise PhysiCellAssetCorrupt(
                        f"PhysiCellAssetCorrupt: {path.name} exceeds {maximum_bytes} bytes"
                    )
                digest.update(chunk)
    except FileNotFoundError as error:
        raise PhysiCellAssetMissing(f"PhysiCellAssetMissing: {path}") from error
    return digest.hexdigest(), size


def verify_release_provenance(config: dict[str, Any]) -> dict[str, Any]:
    release = config["release"]
    request = urllib.request.Request(
        release["api_url"],
        headers={"Accept": "application/vnd.github+json", "User-Agent": "sema-physicell-adapter/1"},
    )
    try:
        with urllib.request.urlopen(request, timeout=float(config["limits"]["network_timeout_s"])) as response:
            payload = response.read(int(config["limits"]["metadata_bytes"]) + 1)
    except OSError as error:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: release metadata unavailable: {error}"
        ) from error
    if len(payload) > int(config["limits"]["metadata_bytes"]):
        raise PhysiCellProvenanceMismatch("PhysiCellProvenanceMismatch: release metadata is oversized")
    metadata = json.loads(payload)
    asset = next((item for item in metadata.get("assets", []) if item.get("name") == release["asset_name"]), None)
    observed = {
        "release_id": metadata.get("id"),
        "tag_name": metadata.get("tag_name"),
        "release_name": metadata.get("name"),
        "draft": metadata.get("draft"),
        "prerelease": metadata.get("prerelease"),
        "published_at": metadata.get("published_at"),
        "asset_id": None if asset is None else asset.get("id"),
        "asset_name": None if asset is None else asset.get("name"),
        "asset_bytes": None if asset is None else asset.get("size"),
        "asset_url": None if asset is None else asset.get("browser_download_url"),
        "asset_uploader": None if asset is None else asset.get("uploader", {}).get("login"),
        "asset_created_at": None if asset is None else asset.get("created_at"),
    }
    expected = {
        "release_id": release["release_id"],
        "tag_name": release["version"],
        "release_name": release["release_name"],
        "draft": False,
        "prerelease": False,
        "published_at": release["published_at"],
        "asset_id": release["asset_id"],
        "asset_name": release["asset_name"],
        "asset_bytes": release["bytes"],
        "asset_url": release["url"],
        "asset_uploader": release["asset_uploader"],
        "asset_created_at": release["asset_created_at"],
    }
    if observed != expected:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: release metadata differs: {observed!r}"
        )
    return observed


def verify_workflow(config: dict[str, Any]) -> dict[str, Any]:
    provenance = config["provenance"]
    request = urllib.request.Request(
        provenance["workflow_url"], headers={"User-Agent": "sema-physicell-adapter/1"}
    )
    try:
        with urllib.request.urlopen(request, timeout=float(config["limits"]["network_timeout_s"])) as response:
            payload = response.read(int(config["limits"]["workflow_bytes"]) + 1)
    except OSError as error:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: build workflow unavailable: {error}"
        ) from error
    if len(payload) > int(config["limits"]["workflow_bytes"]):
        raise PhysiCellProvenanceMismatch("PhysiCellProvenanceMismatch: build workflow is oversized")
    digest = sha256_bytes(payload)
    required_fragments = (
        "runs-on: macos-14",
        "make PHYSICELL_CPP=g++-13 static",
        "lipo -create -output",
        "asset_name: ${{ matrix.projects.short_name }}-macos.tar.gz",
    )
    text = payload.decode()
    if digest != provenance["workflow_sha256"] or not all(fragment in text for fragment in required_fragments):
        raise PhysiCellProvenanceMismatch("PhysiCellProvenanceMismatch: pinned universal build workflow differs")
    return {
        "workflow_url": provenance["workflow_url"],
        "workflow_sha256": digest,
        "tag_commit": provenance["tag_commit"],
        "universal_build_recipe_verified": True,
        "asset_ci_attestation_available": False,
    }


def fetch_archive(config: dict[str, Any], archive: Path) -> str:
    release = config["release"]
    maximum = int(config["limits"]["download_bytes"])
    if archive.exists():
        digest, size = digest_file(archive, maximum)
        if digest != release["sha256"] or size != release["bytes"]:
            raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: cached archive differs from pin")
        return "verified_cached"
    archive.parent.mkdir(parents=True, exist_ok=True)
    temporary: Path | None = None
    request = urllib.request.Request(release["url"], headers={"User-Agent": "sema-physicell-adapter/1"})
    try:
        with urllib.request.urlopen(request, timeout=float(config["limits"]["network_timeout_s"])) as response:
            declared = int(response.headers.get("Content-Length", 0))
            if declared and declared != release["bytes"]:
                raise PhysiCellAssetCorrupt(
                    f"PhysiCellAssetCorrupt: server declared {declared} bytes, expected {release['bytes']}"
                )
            descriptor, name = tempfile.mkstemp(dir=archive.parent, prefix=".physicell-download-")
            temporary = Path(name)
            with os.fdopen(descriptor, "wb") as stream:
                size = 0
                digest = hashlib.sha256()
                while chunk := response.read(1024 * 1024):
                    size += len(chunk)
                    if size > maximum:
                        raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: download exceeds bound")
                    stream.write(chunk)
                    digest.update(chunk)
                stream.flush()
                os.fsync(stream.fileno())
        if size != release["bytes"] or digest.hexdigest() != release["sha256"]:
            raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: downloaded archive differs from pin")
        os.replace(temporary, archive)
        temporary = None
        return "downloaded_verified"
    except OSError as error:
        raise PhysiCellAssetMissing(f"PhysiCellAssetMissing: download failed: {error}") from error
    finally:
        if temporary is not None:
            temporary.unlink(missing_ok=True)


def extract_archive(config: dict[str, Any], archive: Path, destination: Path) -> str:
    expected_files = {
        "project",
        "Makefile",
        "main.cpp",
        "config/cell_rules.csv",
        "config/cells.csv",
        "config/PhysiCell_settings.xml",
        "custom_modules/custom.cpp",
        "custom_modules/custom.h",
        "custom_modules/empty.txt",
    }
    binary = destination / config["binary"]["path"]
    if destination.is_dir():
        verify_binary(config, binary)
        return "verified_cached"
    parent = destination.parent
    parent.mkdir(parents=True, exist_ok=True)
    temporary = Path(tempfile.mkdtemp(dir=parent, prefix=".physicell-extract-"))
    try:
        with tarfile.open(archive, mode="r:gz") as bundle:
            members = bundle.getmembers()
            if len(members) > int(config["limits"]["archive_entries"]):
                raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: archive has too many entries")
            files = {member.name.rstrip("./") for member in members if member.isfile()}
            if files != expected_files:
                raise PhysiCellAssetCorrupt(
                    f"PhysiCellAssetCorrupt: archive members differ: {sorted(files)!r}"
                )
            expanded = sum(member.size for member in members if member.isfile())
            if expanded > int(config["limits"]["expanded_bytes"]):
                raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: expanded archive exceeds bound")
            for member in members:
                target = (temporary / member.name).resolve()
                if not target.is_relative_to(temporary.resolve()) or member.issym() or member.islnk():
                    raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: unsafe archive member")
            bundle.extractall(temporary, filter="data")
        verify_binary(config, temporary / config["binary"]["path"])
        os.replace(temporary, destination)
        return "extracted_verified"
    finally:
        if temporary.exists():
            shutil.rmtree(temporary)


def bounded_tool(arguments: list[str], timeout_s: float, maximum_bytes: int = 65536) -> str:
    try:
        completed = subprocess.run(arguments, capture_output=True, timeout=timeout_s, check=False)
    except (FileNotFoundError, subprocess.TimeoutExpired) as error:
        raise PhysiCellWrongArchitecture(f"PhysiCellWrongArchitecture: inspection failed: {error}") from error
    payload = completed.stdout + completed.stderr
    if len(payload) > maximum_bytes:
        raise PhysiCellWrongArchitecture("PhysiCellWrongArchitecture: inspection output exceeds bound")
    if completed.returncode != 0:
        raise PhysiCellWrongArchitecture(
            f"PhysiCellWrongArchitecture: {' '.join(arguments)} failed: {payload.decode(errors='replace')}"
        )
    return completed.stdout.decode(errors="strict")


def verify_binary(config: dict[str, Any], binary: Path) -> dict[str, Any]:
    binary_config = config["binary"]
    digest, size = digest_file(binary, int(config["limits"]["expanded_bytes"]))
    if digest != binary_config["sha256"] or size != binary_config["bytes"]:
        raise PhysiCellAssetCorrupt("PhysiCellAssetCorrupt: executable differs from pin")
    architectures = bounded_tool(
        ["/usr/bin/lipo", "-archs", str(binary)], float(config["limits"]["inspect_timeout_s"])
    ).strip().split()
    required = list(binary_config["architectures"])
    if sorted(architectures) != sorted(required) or platform.machine() != binary_config["host_architecture"]:
        raise PhysiCellWrongArchitecture(
            f"PhysiCellWrongArchitecture: binary={architectures!r}, host={platform.machine()!r}"
        )
    dependency_output = bounded_tool(
        ["/usr/bin/otool", "-arch", binary_config["host_architecture"], "-L", str(binary)],
        float(config["limits"]["inspect_timeout_s"]),
    )
    dependencies = [
        line.strip().split(" ", 1)[0]
        for line in dependency_output.splitlines()[1:]
        if line.strip()
    ]
    if dependencies != list(binary_config["arm64_dependencies"]):
        raise PhysiCellWrongArchitecture(
            f"PhysiCellWrongArchitecture: arm64 dependencies differ: {dependencies!r}"
        )
    return {
        "binary_path": str(binary),
        "binary_sha256": digest,
        "binary_bytes": size,
        "architectures": architectures,
        "host_architecture": platform.machine(),
        "arm64_dependencies": dependencies,
        "architecture_verified": True,
    }


def prepare(config_path: str = "physicell.toml", verify_remote: bool = True) -> dict[str, Any]:
    config, _ = load_config(config_path)
    cache = confined_cache(config)
    archive = cache / config["cache"]["archive"]
    destination = cache / config["cache"]["model_directory"]
    release_evidence = verify_release_provenance(config) if verify_remote else {}
    workflow_evidence = verify_workflow(config) if verify_remote else {}
    archive_state = fetch_archive(config, archive)
    extract_state = extract_archive(config, archive, destination)
    binary_evidence = verify_binary(config, destination / config["binary"]["path"])
    source_text = (destination / "main.cpp").read_text()
    license_verified = (
        "BSD 3-Clause License" in source_text
        and "Redistribution and use in source and binary forms" in source_text
    )
    if not license_verified:
        raise PhysiCellProvenanceMismatch("PhysiCellProvenanceMismatch: BSD-3-Clause notice missing")
    result = {
        "schema": "sema.physicell-fetch/v1",
        "version": config["release"]["version"],
        "asset_url": config["release"]["url"],
        "asset_sha256": config["release"]["sha256"],
        "asset_bytes": config["release"]["bytes"],
        "archive_state": archive_state,
        "extract_state": extract_state,
        "license": config["provenance"]["license"],
        "license_verified": license_verified,
        **release_evidence,
        **workflow_evidence,
        **binary_evidence,
    }
    result["evidence_sha256"] = sha256_bytes(canonical_json(result))
    manifest = cache / config["cache"]["manifest"]
    atomic_write(manifest, json.dumps(result, sort_keys=True, indent=2).encode() + b"\n")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Fetch and verify the pinned PhysiCell 1.14.2 macOS asset"
    )
    parser.add_argument("--config", default="physicell.toml")
    parser.add_argument("--output", default="runs/physicell/fetch.json")
    parser.add_argument(
        "--offline",
        action="store_true",
        help="verify pinned cache without remote provenance calls",
    )
    arguments = parser.parse_args()
    result = prepare(arguments.config, verify_remote=not arguments.offline)
    output = (PROJECT_ROOT / arguments.output).resolve()
    run_root = (PROJECT_ROOT / "runs/physicell").resolve()
    if not output.is_relative_to(run_root):
        raise PhysiCellFetchError(
            "PhysiCellConfigInvalid: fetch output must stay inside runs/physicell"
        )
    atomic_write(output, json.dumps(result, sort_keys=True, indent=2).encode() + b"\n")
    print(json.dumps(result, sort_keys=True))
