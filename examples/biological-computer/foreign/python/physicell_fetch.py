from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import selectors
import shutil
import signal
import subprocess
import tarfile
import tempfile
import time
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


class OwnedProcessTimeout(RuntimeError):
    pass


class OwnedProcessOutputOverflow(RuntimeError):
    pass


class OwnedProcessFailure(RuntimeError):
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
    raw = Path(config["cache"]["directory"])
    if raw.is_absolute():
        raise PhysiCellFetchError(
            "PhysiCellConfigInvalid: cache directory must be project-relative"
        )
    cache = (PROJECT_ROOT / raw).resolve()
    if not cache.is_relative_to(PROJECT_ROOT):
        raise PhysiCellFetchError("PhysiCellConfigInvalid: cache must stay inside the project")
    return cache


def confined_relative(base: Path, raw_path: str, label: str) -> Path:
    raw = Path(raw_path)
    if raw.is_absolute():
        raise PhysiCellFetchError(f"PhysiCellConfigInvalid: {label} must be relative")
    path = (base / raw).resolve()
    if path == base.resolve() or not path.is_relative_to(base.resolve()):
        raise PhysiCellFetchError(
            f"PhysiCellConfigInvalid: {label} must stay inside its parent"
        )
    return path


def project_relative(path: Path) -> str:
    resolved = path.resolve()
    if not resolved.is_relative_to(PROJECT_ROOT):
        raise PhysiCellFetchError(
            "PhysiCellConfigInvalid: recorded path must stay inside the project"
        )
    return resolved.relative_to(PROJECT_ROOT).as_posix()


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


def read_remote_json(url: str, config: dict[str, Any], label: str) -> dict[str, Any]:
    request = urllib.request.Request(
        url,
        headers={
            "Accept": "application/vnd.github+json",
            "User-Agent": "sema-physicell-adapter/1",
        },
    )
    try:
        with urllib.request.urlopen(
            request, timeout=float(config["limits"]["network_timeout_s"])
        ) as response:
            payload = response.read(int(config["limits"]["metadata_bytes"]) + 1)
    except OSError as error:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: {label} unavailable: {error}"
        ) from error
    if len(payload) > int(config["limits"]["metadata_bytes"]):
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: {label} is oversized"
        )
    try:
        value = json.loads(payload)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: {label} is invalid JSON"
        ) from error
    if not isinstance(value, dict):
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: {label} must be an object"
        )
    return value


def verify_tag_commit(config: dict[str, Any]) -> dict[str, Any]:
    provenance = config["provenance"]
    reference = read_remote_json(
        provenance["tag_ref_api_url"], config, "tag reference metadata"
    )
    if reference.get("ref") != f"refs/tags/{config['release']['version']}":
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: tag reference name differs"
        )
    target = reference.get("object")
    if not isinstance(target, dict):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: tag reference target is missing"
        )
    reference_sha = target.get("sha")
    target_type = target.get("type")
    target_url = target.get("url")
    if (
        reference_sha != provenance["tag_ref_sha"]
        or target_type != provenance["tag_ref_type"]
    ):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: pinned tag reference object differs"
        )
    depth = 0
    maximum_depth = int(config["limits"]["tag_dereference_depth"])
    while target_type == "tag":
        if depth >= maximum_depth or not isinstance(target_url, str):
            raise PhysiCellProvenanceMismatch(
                "PhysiCellProvenanceMismatch: annotated tag dereference exceeds bound"
            )
        tag_object = read_remote_json(target_url, config, "annotated tag object")
        target = tag_object.get("object")
        if not isinstance(target, dict):
            raise PhysiCellProvenanceMismatch(
                "PhysiCellProvenanceMismatch: annotated tag target is missing"
            )
        target_type = target.get("type")
        target_url = target.get("url")
        depth += 1
    commit = target.get("sha")
    if (
        target_type != "commit"
        or not isinstance(commit, str)
        or commit != provenance["tag_commit"]
    ):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: release tag does not resolve to workflow commit"
        )
    if depth != int(provenance["tag_dereference_depth"]):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: tag dereference depth differs"
        )
    return {
        "tag_ref_api_url": provenance["tag_ref_api_url"],
        "tag_ref_sha": reference_sha,
        "tag_ref_type": reference.get("object", {}).get("type"),
        "tag_dereference_depth": depth,
        "tag_commit": commit,
        "tag_commit_verified": True,
    }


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
        "workflow_commit": provenance["tag_commit"],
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


def _process_group_exists(process_group: int) -> bool:
    try:
        os.killpg(process_group, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def _terminate_process_group(process: subprocess.Popen[bytes]) -> None:
    process_group = process.pid
    try:
        os.killpg(process_group, signal.SIGTERM)
    except ProcessLookupError:
        pass
    grace_deadline = time.monotonic() + 0.2
    while _process_group_exists(process_group) and time.monotonic() < grace_deadline:
        time.sleep(0.01)
    if _process_group_exists(process_group):
        try:
            os.killpg(process_group, signal.SIGKILL)
        except ProcessLookupError:
            pass
    try:
        process.wait(timeout=0.5)
    except subprocess.TimeoutExpired:
        try:
            process.kill()
        except ProcessLookupError:
            pass
        try:
            process.wait(timeout=0.5)
        except subprocess.TimeoutExpired as error:
            raise OwnedProcessFailure(
                "process leader survived SIGKILL"
            ) from error
    disappearance_deadline = time.monotonic() + 0.5
    while _process_group_exists(process_group) and time.monotonic() < disappearance_deadline:
        time.sleep(0.01)
    if _process_group_exists(process_group):
        raise OwnedProcessFailure("process group survived SIGKILL")


def run_owned_process(
    arguments: list[str],
    timeout_s: float,
    maximum_bytes: int,
    *,
    cwd: Path | None = None,
    env: dict[str, str] | None = None,
) -> tuple[bytes, bytes, int, float]:
    if timeout_s <= 0.0 or maximum_bytes < 0:
        raise OwnedProcessFailure("invalid process bounds")
    started = time.monotonic()
    try:
        process = subprocess.Popen(
            arguments,
            cwd=cwd,
            env=env,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            start_new_session=True,
        )
    except OSError as error:
        raise OwnedProcessFailure(str(error)) from error
    assert process.stdout is not None and process.stderr is not None
    selector = selectors.DefaultSelector()
    streams = ((process.stdout, bytearray()), (process.stderr, bytearray()))
    for stream, _ in streams:
        os.set_blocking(stream.fileno(), False)
        selector.register(stream, selectors.EVENT_READ)
    total = 0
    deadline = started + timeout_s
    leader_cleaned = False
    try:
        while selector.get_map():
            remaining = deadline - time.monotonic()
            if remaining <= 0.0:
                raise OwnedProcessTimeout(f"exceeded {timeout_s} seconds")
            ready = selector.select(min(remaining, 0.05))
            for key, _ in ready:
                stream = key.fileobj
                try:
                    chunk = os.read(stream.fileno(), min(65536, maximum_bytes - total + 1))
                except BlockingIOError:
                    continue
                if not chunk:
                    selector.unregister(stream)
                    stream.close()
                    continue
                total += len(chunk)
                if total > maximum_bytes:
                    raise OwnedProcessOutputOverflow(
                        f"captured output exceeds {maximum_bytes} bytes"
                    )
                if stream is process.stdout:
                    streams[0][1].extend(chunk)
                else:
                    streams[1][1].extend(chunk)
            returncode = process.poll()
            if returncode is not None and not leader_cleaned:
                # A leader must not publish success/failure while descendants retain its pipes.
                _terminate_process_group(process)
                leader_cleaned = True
        try:
            returncode = process.wait(timeout=max(0.0, deadline - time.monotonic()))
        except subprocess.TimeoutExpired as error:
            raise OwnedProcessTimeout(f"exceeded {timeout_s} seconds") from error
        _terminate_process_group(process)
        return (
            bytes(streams[0][1]),
            bytes(streams[1][1]),
            returncode,
            time.monotonic() - started,
        )
    except OwnedProcessTimeout as error:
        try:
            _terminate_process_group(process)
        except OwnedProcessFailure as cleanup_error:
            raise OwnedProcessTimeout(
                f"{error}; process-group cleanup failed: {cleanup_error}"
            ) from cleanup_error
        raise
    except OwnedProcessOutputOverflow as error:
        try:
            _terminate_process_group(process)
        except OwnedProcessFailure as cleanup_error:
            raise OwnedProcessOutputOverflow(
                f"{error}; process-group cleanup failed: {cleanup_error}"
            ) from cleanup_error
        raise
    except BaseException as error:
        try:
            _terminate_process_group(process)
        except OwnedProcessFailure as cleanup_error:
            raise cleanup_error from error
        raise
    finally:
        selector.close()
        for stream, _ in streams:
            stream.close()


def bounded_tool(arguments: list[str], timeout_s: float, maximum_bytes: int = 65536) -> str:
    try:
        stdout, stderr, returncode, _ = run_owned_process(
            arguments, timeout_s, maximum_bytes
        )
    except (OwnedProcessFailure, OwnedProcessTimeout, OwnedProcessOutputOverflow) as error:
        raise PhysiCellWrongArchitecture(
            f"PhysiCellWrongArchitecture: inspection failed: {error}"
        ) from error
    payload = stdout + stderr
    if returncode != 0:
        raise PhysiCellWrongArchitecture(
            f"PhysiCellWrongArchitecture: {' '.join(arguments)} failed: {payload.decode(errors='replace')}"
        )
    try:
        return stdout.decode(errors="strict")
    except UnicodeDecodeError as error:
        raise PhysiCellWrongArchitecture(
            "PhysiCellWrongArchitecture: inspection output is not UTF-8"
        ) from error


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
        "binary_sha256": digest,
        "binary_bytes": size,
        "architectures": architectures,
        "host_architecture": platform.machine(),
        "arm64_dependencies": dependencies,
        "architecture_verified": True,
    }


def _unique_manifest_object(pairs: list[tuple[str, Any]]) -> dict[str, Any]:
    result: dict[str, Any] = {}
    for key, value in pairs:
        if key in result:
            raise PhysiCellProvenanceMismatch(
                f"PhysiCellProvenanceMismatch: duplicate manifest field {key!r}"
            )
        result[key] = value
    return result


def verify_cached_provenance(config_path: str = "physicell.toml") -> dict[str, Any]:
    config, _ = load_config(config_path)
    if config["fetch_manifest"]["remote_verification_required"] is not True:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: retained provenance is not required"
        )
    cache = confined_cache(config)
    archive = confined_relative(cache, config["cache"]["archive"], "archive path")
    destination = confined_relative(
        cache, config["cache"]["model_directory"], "model directory"
    )
    binary = confined_relative(destination, config["binary"]["path"], "binary path")
    manifest_path = confined_relative(
        cache, config["cache"]["manifest"], "manifest path"
    )
    maximum = int(config["fetch_manifest"]["maximum_bytes"])
    try:
        with manifest_path.open("rb") as stream:
            payload = stream.read(maximum + 1)
    except FileNotFoundError as error:
        raise PhysiCellAssetMissing(
            f"PhysiCellAssetMissing: retained manifest {manifest_path}"
        ) from error
    if len(payload) > maximum:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: retained manifest exceeds bound"
        )
    try:
        manifest = json.loads(
            payload,
            object_pairs_hook=_unique_manifest_object,
            parse_constant=lambda value: (_ for _ in ()).throw(
                ValueError(f"non-finite JSON value {value}")
            ),
        )
    except (UnicodeDecodeError, json.JSONDecodeError, ValueError) as error:
        raise PhysiCellProvenanceMismatch(
            f"PhysiCellProvenanceMismatch: retained manifest is invalid: {error}"
        ) from error
    if not isinstance(manifest, dict):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: retained manifest must be an object"
        )
    evidence_sha256 = manifest.get("evidence_sha256")
    evidence = {key: value for key, value in manifest.items() if key != "evidence_sha256"}
    if (
        not isinstance(evidence_sha256, str)
        or len(evidence_sha256) != 64
        or sha256_bytes(canonical_json(evidence)) != evidence_sha256
    ):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: retained manifest self-digest differs"
        )
    archive_sha256, archive_bytes = digest_file(
        archive, int(config["limits"]["download_bytes"])
    )
    release = config["release"]
    if archive_sha256 != release["sha256"] or archive_bytes != release["bytes"]:
        raise PhysiCellAssetCorrupt(
            "PhysiCellAssetCorrupt: retained archive differs from pin"
        )
    binary_evidence = verify_binary(config, binary)
    provenance = config["provenance"]
    expected = {
        "schema": config["fetch_manifest"]["schema"],
        "version": release["version"],
        "asset_url": release["url"],
        "asset_sha256": release["sha256"],
        "asset_bytes": release["bytes"],
        "archive_path": project_relative(archive),
        "release_id": release["release_id"],
        "tag_name": release["version"],
        "release_name": release["release_name"],
        "draft": False,
        "prerelease": False,
        "published_at": release["published_at"],
        "asset_id": release["asset_id"],
        "asset_name": release["asset_name"],
        "asset_uploader": release["asset_uploader"],
        "asset_created_at": release["asset_created_at"],
        "tag_ref_api_url": provenance["tag_ref_api_url"],
        "tag_ref_sha": provenance["tag_ref_sha"],
        "tag_ref_type": provenance["tag_ref_type"],
        "tag_dereference_depth": provenance["tag_dereference_depth"],
        "tag_commit": provenance["tag_commit"],
        "tag_commit_verified": True,
        "workflow_url": provenance["workflow_url"],
        "workflow_sha256": provenance["workflow_sha256"],
        "workflow_commit": provenance["tag_commit"],
        "universal_build_recipe_verified": True,
        "asset_ci_attestation_available": False,
        "remote_verified": True,
        "license": provenance["license"],
        "license_verified": True,
        "binary_path": project_relative(binary),
        **binary_evidence,
    }
    allowed_states = {
        "archive_state": {"downloaded_verified", "verified_cached"},
        "extract_state": {"extracted_verified", "verified_cached"},
    }
    expected_keys = {*expected, *allowed_states, "evidence_sha256"}
    mismatches = [
        key for key, value in expected.items() if manifest.get(key) != value
    ]
    mismatches.extend(
        key for key, states in allowed_states.items() if manifest.get(key) not in states
    )
    if set(manifest) != expected_keys or mismatches:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: retained manifest identities differ"
        )
    source_path = confined_relative(destination, "main.cpp", "license source path")
    source_text = source_path.read_text()
    if (
        "BSD 3-Clause License" not in source_text
        or "Redistribution and use in source and binary forms" not in source_text
    ):
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: retained BSD-3-Clause notice missing"
        )
    result = {
        "schema": "sema.physicell-cache-verification/v1",
        "status": "retained_provenance_verified",
        "remote_refreshed": False,
        "retained_remote_verified": True,
        "manifest_path": project_relative(manifest_path),
        "manifest_sha256": sha256_bytes(payload),
        "retained_evidence_sha256": evidence_sha256,
        "archive_path": project_relative(archive),
        "archive_sha256": archive_sha256,
        "archive_bytes": archive_bytes,
        "binary_path": project_relative(binary),
        **binary_evidence,
    }
    result["cache_verification_sha256"] = sha256_bytes(canonical_json(result))
    return result


def prepare(config_path: str = "physicell.toml", verify_remote: bool = True) -> dict[str, Any]:
    if not verify_remote:
        return verify_cached_provenance(config_path)
    config, _ = load_config(config_path)
    cache = confined_cache(config)
    archive = confined_relative(cache, config["cache"]["archive"], "archive path")
    destination = confined_relative(
        cache, config["cache"]["model_directory"], "model directory"
    )
    binary = confined_relative(destination, config["binary"]["path"], "binary path")
    manifest = confined_relative(cache, config["cache"]["manifest"], "manifest path")
    release_evidence = verify_release_provenance(config)
    tag_evidence = verify_tag_commit(config)
    workflow_evidence = verify_workflow(config)
    archive_state = fetch_archive(config, archive)
    extract_state = extract_archive(config, archive, destination)
    binary_evidence = verify_binary(config, binary)
    source_path = confined_relative(destination, "main.cpp", "license source path")
    source_text = source_path.read_text()
    license_verified = (
        "BSD 3-Clause License" in source_text
        and "Redistribution and use in source and binary forms" in source_text
    )
    if not license_verified:
        raise PhysiCellProvenanceMismatch(
            "PhysiCellProvenanceMismatch: BSD-3-Clause notice missing"
        )
    result = {
        "schema": "sema.physicell-fetch/v1",
        "version": config["release"]["version"],
        "asset_url": config["release"]["url"],
        "asset_sha256": config["release"]["sha256"],
        "asset_bytes": config["release"]["bytes"],
        "archive_path": project_relative(archive),
        "archive_state": archive_state,
        "extract_state": extract_state,
        "license": config["provenance"]["license"],
        "license_verified": license_verified,
        "binary_path": project_relative(binary),
        "remote_verified": True,
        **release_evidence,
        **tag_evidence,
        **workflow_evidence,
        **binary_evidence,
    }
    result["evidence_sha256"] = sha256_bytes(canonical_json(result))
    atomic_write(manifest, json.dumps(result, sort_keys=True, indent=2).encode() + b"\n")
    return result


if __name__ == "__main__":
    parser = argparse.ArgumentParser(
        description="Fetch and verify the pinned PhysiCell 1.14.2 macOS asset"
    )
    parser.add_argument("--config", default="physicell.toml")
    parser.add_argument("--output", default="runs/physicell/fetch.json")
    parser.add_argument(
        "--verify-cache",
        action="store_true",
        help="verify confined cached assets and retained provenance without claiming a new remote check",
    )
    arguments = parser.parse_args()
    result = prepare(arguments.config, verify_remote=not arguments.verify_cache)
    if arguments.verify_cache:
        print(json.dumps(result, sort_keys=True))
        raise SystemExit(0)
    output = (PROJECT_ROOT / arguments.output).resolve()
    run_root = (PROJECT_ROOT / "runs/physicell").resolve()
    if not output.is_relative_to(run_root):
        raise PhysiCellFetchError(
            "PhysiCellConfigInvalid: fetch output must stay inside runs/physicell"
        )
    atomic_write(output, json.dumps(result, sort_keys=True, indent=2).encode() + b"\n")
    print(json.dumps(result, sort_keys=True))
