#!/usr/bin/env python3
"""Generate and merge bounded release evidence for Sema modular construction."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform as host_platform
import re
import stat
import subprocess
import sys
import tarfile
import tempfile
import threading
import time
import tomllib
import zipfile
from contextlib import contextmanager
from pathlib import Path, PurePath
from typing import Any, BinaryIO, Callable, Iterator, NamedTuple

import validate_scientific_conformance as conformance


OPERATION_ID = "domain_ops.construct_modular"
EXTRACTION_SCHEMA = "sema.scientific-archive-extraction/v1"
SHARD_SCHEMA = "sema.scientific-platform-evidence-shard/v3"
REPORT_SCHEMA = "sema.scientific-machine-evidence-report/v3"
FINAL_SCHEMA = "sema.scientific-machine-evidence/v3"
PROTOCOL_SCHEMA = "sema.scientific-machine-evidence-protocol/v2"
MAX_JSON_BYTES = 256 * 1024
MAX_REPORT_BYTES = 1024 * 1024
MAX_OUTPUT_BYTES = 1024 * 1024
MAX_BINARY_BYTES = 512 * 1024 * 1024
MAX_ARCHIVE_BYTES = 768 * 1024 * 1024
MAX_ARCHIVE_MEMBERS = 4096
MAX_ARCHIVE_UNCOMPRESSED_BYTES = 1024 * 1024 * 1024
MAX_ARCHIVE_EXPANSION_RATIO = 200
MAX_GIT_BYTES = 64 * 1024 * 1024
IO_CHUNK_BYTES = 1024 * 1024
SUBPROCESS_TIMEOUT_SECONDS = 30.0
TOOL_PATH = Path(__file__).resolve()
DIST_VERSION = "0.32.0"


class PlatformSpec(NamedTuple):
    target_triple: str
    system: str
    machines: tuple[str, ...]
    binary_name: str
    binary_format: str


PLATFORMS = {
    "macos-arm64": PlatformSpec(
        "aarch64-apple-darwin",
        "darwin",
        ("arm64", "aarch64"),
        "sema",
        "macho-arm64",
    ),
    "linux-x86_64": PlatformSpec(
        "x86_64-unknown-linux-gnu",
        "linux",
        ("x86_64", "amd64"),
        "sema",
        "elf-x86_64",
    ),
    "windows-x86_64": PlatformSpec(
        "x86_64-pc-windows-msvc",
        "windows",
        ("amd64", "x86_64"),
        "sema.exe",
        "pe-x86_64",
    ),
}
REQUIRED_PLATFORMS = tuple(PLATFORMS)

SUCCESS_SOURCE = """def main() -> any !{observe.record}:
    a = modint(-3, 7)
    b = Modular(5, 7)
    print(a.value)
    print(a.modulus)
    print((a + b).value)
    print(Modular(-3, 7).value)
"""
REJECTION_SOURCES = {
    "tensor": "def main() -> any !{}:\n    return modint(tensor([1, 2]), 7)\n",
    "matrix": "def main() -> any !{}:\n    return Modular(tensor([[1, 2], [3, 4]]), 7)\n",
    "bridge": """bridge python.inline echo from "foreign/echo.py":
    expose def bounce(value: any) -> any !{ffi.call}:
        pass

def main() -> any !{ffi.call}:
    return echo.bounce(modint(3, 7))
""",
}
FOREIGN_ECHO = "def bounce(value):\n    return value\n"
WORKLOAD = {
    "success": {"src/main.sema": SUCCESS_SOURCE},
    "tensor": {"src/main.sema": REJECTION_SOURCES["tensor"]},
    "matrix": {"src/main.sema": REJECTION_SOURCES["matrix"]},
    "bridge": {
        "src/main.sema": REJECTION_SOURCES["bridge"],
        "foreign/echo.py": FOREIGN_ECHO,
    },
}
PROTOCOL = {
    "schema": PROTOCOL_SCHEMA,
    "operation_id": OPERATION_ID,
    "python": {"implementation": "cpython", "version": "3.12.12"},
    "limits": {
        "subprocess_timeout_seconds": int(SUBPROCESS_TIMEOUT_SECONDS),
        "output_bytes": MAX_OUTPUT_BYTES,
    },
    "platforms": {
        name: {
            "target_triple": spec.target_triple,
            "system": spec.system,
            "machines": list(spec.machines),
            "binary_name": spec.binary_name,
            "binary_format": spec.binary_format,
        }
        for name, spec in PLATFORMS.items()
    },
    "success": {"engines": ["tree", "vm"], "stdout": "4\n7\n2\n4\n"},
    "rejections": {
        name: {"kind": kind, "stage": "runtime-self-repair"}
        for name, kind in (("tensor", "TypeError"), ("matrix", "TypeError"), ("bridge", "BridgeArgumentError"))
    },
    "toolchain": {"rustc": "1.98.0", "cargo": "1.98.0"},
    "native_scope": "Same-ISA physical or native VM only; administrator provenance is required. OS probes alone cannot disprove hidden emulation. No Wine, translation, ARM substitute, or performance qualification.",
}
SHARD_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "source_sha256",
    "tree_sha256",
    "commit_sha",
    "protocol_sha256",
    "test_sha256",
    "platform",
    "executor",
    "target_triple",
    "binary_sha256",
    "archive",
    "report",
    "report_sha256",
}
REPORT_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "commit_sha",
    "platform",
    "executor",
    "target_triple",
    "binary_sha256",
    "archive",
    "python",
    "cases",
}
ARCHIVE_FIELDS = {"name", "sha256", "member"}
EXTRACTION_FIELDS = {"schema", "target_triple", "archive", "binary_sha256"}
FINAL_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "source_sha256",
    "tree_sha256",
    "commit_sha",
    "protocol_sha256",
    "test_sha256",
    "platforms",
}
FINAL_PLATFORM_FIELDS = {
    "platform",
    "executor",
    "target_triple",
    "binary_sha256",
    "archive",
    "report",
    "report_sha256",
    "result",
}
PYTHON_FIELDS = {"implementation", "version", "machine", "binary_sha256"}
CASE_FIELDS = {"id", "result", "exit_code", "stdout", "stderr", "elapsed_ms", "error"}
CASE_IDS = (
    "version",
    "success.tree",
    "success.vm",
    "reject.tensor.tree",
    "reject.tensor.vm",
    "reject.matrix.tree",
    "reject.matrix.vm",
    "reject.bridge.tree",
    "reject.bridge.vm",
)


class EvidenceError(RuntimeError):
    """A fail-closed evidence validation error."""


HostProbe = Callable[[], tuple[str, str]]
BinaryProbe = Callable[[Path, PlatformSpec], None]
PythonProbe = Callable[[Path, PlatformSpec, float], dict[str, str]]


def _canonical_json(value: Any) -> bytes:
    return (json.dumps(value, sort_keys=True, separators=(",", ":")) + "\n").encode()


def _sha256(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


def _exact_fields(value: Any, fields: set[str], label: str) -> dict[str, Any]:
    if not isinstance(value, dict) or set(value) != fields:
        raise EvidenceError(f"{label}: fields must be exactly {sorted(fields)}")
    return value


def _bounded_file(path: Path, limit: int, label: str) -> bytes:
    try:
        info = path.lstat()
    except OSError as exc:
        raise EvidenceError(f"{label}: cannot stat {path}: {exc}") from exc
    if stat.S_ISLNK(info.st_mode) or not stat.S_ISREG(info.st_mode):
        raise EvidenceError(f"{label}: must be a regular non-symlink file: {path}")
    if info.st_size <= 0 or info.st_size > limit:
        raise EvidenceError(f"{label}: size must be in 1..={limit} bytes: {path}")
    try:
        data = path.read_bytes()
    except OSError as exc:
        raise EvidenceError(f"{label}: cannot read {path}: {exc}") from exc
    if len(data) != info.st_size:
        raise EvidenceError(f"{label}: file changed while being read: {path}")
    return data


def _json_file(path: Path, limit: int, label: str) -> dict[str, Any]:
    raw = _bounded_file(path, limit, label)
    try:
        value = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise EvidenceError(f"{label}: invalid UTF-8 JSON: {exc}") from exc
    if not isinstance(value, dict):
        raise EvidenceError(f"{label}: JSON root must be an object")
    return value


def _unlink_output(path: Path) -> None:
    try:
        info = path.lstat()
    except FileNotFoundError:
        return
    except OSError as exc:
        raise EvidenceError(f"cannot inspect stale output {path}: {exc}") from exc
    if stat.S_ISDIR(info.st_mode):
        raise EvidenceError(f"refusing to replace output directory {path}")
    try:
        path.unlink()
    except OSError as exc:
        raise EvidenceError(f"cannot remove stale output {path}: {exc}") from exc


def _write_atomic(path: Path, data: bytes) -> None:
    if len(data) > MAX_REPORT_BYTES:
        raise EvidenceError(f"output exceeds {MAX_REPORT_BYTES} bytes: {path}")
    parent = path.parent.resolve()
    if not parent.is_dir():
        raise EvidenceError(f"output parent must exist: {parent}")
    descriptor, temporary = tempfile.mkstemp(prefix=f".{path.name}.", dir=parent)
    try:
        with os.fdopen(descriptor, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(temporary, path)
    except OSError as exc:
        try:
            Path(temporary).unlink()
        except OSError:
            pass
        raise EvidenceError(f"cannot atomically write {path}: {exc}") from exc


def _safe_archive_name(name: str, *, directory: bool) -> str:
    if not name or "\0" in name or "\\" in name or name.startswith("/"):
        raise EvidenceError(f"archive member has an unsafe path: {name!r}")
    parts = name.split("/")
    if directory and parts[-1] == "":
        parts.pop()
    if not parts or any(part in {"", ".", ".."} for part in parts):
        raise EvidenceError(f"archive member has an unsafe path: {name!r}")
    if ":" in parts[0]:
        raise EvidenceError(f"archive member has a drive-qualified path: {name!r}")
    return "/".join(parts)


def _copy_member(source: Any, output: Path, expected_bytes: int) -> None:
    if expected_bytes <= 0 or expected_bytes > MAX_BINARY_BYTES:
        raise EvidenceError(f"packaged binary size must be in 1..={MAX_BINARY_BYTES} bytes")
    parent = output.parent.resolve()
    if not parent.is_dir():
        raise EvidenceError(f"output parent must exist: {parent}")
    descriptor, temporary = tempfile.mkstemp(prefix=f".{output.name}.", dir=parent)
    written = 0
    try:
        with os.fdopen(descriptor, "wb") as handle:
            while chunk := source.read(IO_CHUNK_BYTES):
                written += len(chunk)
                if written > expected_bytes or written > MAX_BINARY_BYTES:
                    raise EvidenceError("archive member expanded beyond its declared size")
                handle.write(chunk)
            if written != expected_bytes:
                raise EvidenceError("archive member size differs from its declared size")
            handle.flush()
            os.fsync(handle.fileno())
        os.chmod(temporary, 0o755)
        os.replace(temporary, output)
    except (OSError, EOFError) as exc:
        raise EvidenceError(f"cannot atomically extract {output}: {exc}") from exc
    finally:
        try:
            Path(temporary).unlink()
        except FileNotFoundError:
            pass
        except OSError:
            pass


def _zip_binary(archive: Any, member_name: str, output: Path) -> None:
    seen = set()
    selected = None
    total_bytes = 0
    compressed_bytes = 0
    with zipfile.ZipFile(archive) as bundle:
        members = bundle.infolist()
        if not members or len(members) > MAX_ARCHIVE_MEMBERS:
            raise EvidenceError(f"ZIP member count must be in 1..={MAX_ARCHIVE_MEMBERS}")
        for member in members:
            name = _safe_archive_name(member.filename, directory=member.is_dir())
            if name in seen:
                raise EvidenceError(f"ZIP contains duplicate member {name!r}")
            seen.add(name)
            mode = member.external_attr >> 16
            file_type = stat.S_IFMT(mode)
            if file_type not in {0, stat.S_IFREG, stat.S_IFDIR}:
                raise EvidenceError(f"ZIP contains a link or device member {name!r}")
            if member.is_dir() != (file_type == stat.S_IFDIR) and file_type != 0:
                raise EvidenceError(f"ZIP member type disagrees with its path: {name!r}")
            if member.flag_bits & 1:
                raise EvidenceError(f"ZIP contains encrypted member {name!r}")
            if member.compress_type not in {zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED}:
                raise EvidenceError(f"ZIP member uses unsupported compression: {name!r}")
            if member.file_size < 0 or member.compress_size < 0:
                raise EvidenceError(f"ZIP member has an invalid size: {name!r}")
            total_bytes += member.file_size
            compressed_bytes += member.compress_size
            if total_bytes > MAX_ARCHIVE_UNCOMPRESSED_BYTES:
                raise EvidenceError("ZIP uncompressed size exceeds the evidence bound")
            if name == member_name:
                if member.is_dir() or selected is not None:
                    raise EvidenceError("ZIP executable member is missing or duplicated")
                selected = member
        if total_bytes > max(1, compressed_bytes) * MAX_ARCHIVE_EXPANSION_RATIO:
            raise EvidenceError("ZIP expansion ratio exceeds the evidence bound")
        if selected is None:
            raise EvidenceError(f"ZIP does not contain exact executable member {member_name!r}")
        try:
            with bundle.open(selected, "r") as source:
                _copy_member(source, output, selected.file_size)
        except (NotImplementedError, RuntimeError, zipfile.BadZipFile, OSError) as exc:
            raise EvidenceError(f"cannot read ZIP executable member: {exc}") from exc


def _tar_binary(
    archive: Any, mode: str, member_name: str, output: Path, archive_bytes: int
) -> None:
    seen = set()
    selected = False
    total_bytes = 0
    descriptor, candidate_name = tempfile.mkstemp(prefix=f".{output.name}.candidate.", dir=output.parent)
    os.close(descriptor)
    candidate = Path(candidate_name)
    candidate.unlink()
    try:
        with tarfile.open(fileobj=archive, mode=mode) as bundle:
            for count, member in enumerate(bundle, start=1):
                if count > MAX_ARCHIVE_MEMBERS:
                    raise EvidenceError(f"tar member count exceeds {MAX_ARCHIVE_MEMBERS}")
                name = _safe_archive_name(member.name, directory=member.isdir())
                if name in seen:
                    raise EvidenceError(f"tar contains duplicate member {name!r}")
                seen.add(name)
                if not (member.isdir() or member.isreg()):
                    raise EvidenceError(f"tar contains a link or device member {name!r}")
                if member.size < 0:
                    raise EvidenceError(f"tar member has an invalid size: {name!r}")
                total_bytes += member.size
                if total_bytes > MAX_ARCHIVE_UNCOMPRESSED_BYTES:
                    raise EvidenceError("tar uncompressed size exceeds the evidence bound")
                if total_bytes > archive_bytes * MAX_ARCHIVE_EXPANSION_RATIO:
                    raise EvidenceError("tar expansion ratio exceeds the evidence bound")
                if name == member_name:
                    if not member.isreg() or selected:
                        raise EvidenceError("tar executable member is missing or duplicated")
                    source = bundle.extractfile(member)
                    if source is None:
                        raise EvidenceError("tar executable member cannot be read")
                    with source:
                        _copy_member(source, candidate, member.size)
                    selected = True
        if not selected:
            raise EvidenceError(f"tar does not contain exact executable member {member_name!r}")
        os.replace(candidate, output)
    finally:
        try:
            candidate.unlink()
        except FileNotFoundError:
            pass


def _archive_type(name: str) -> str:
    if name.endswith(".zip"):
        return "zip"
    for suffix, mode in ((".tar.xz", "r|xz"), (".tar.gz", "r|gz")):
        if name.endswith(suffix):
            return mode
    raise EvidenceError(f"unsupported cargo-dist archive type: {name!r}")


def _expected_archive_member(name: str, spec: PlatformSpec) -> str:
    archive_type = _archive_type(name)
    if archive_type == "zip":
        return spec.binary_name
    suffix = ".tar.xz" if archive_type == "r|xz" else ".tar.gz"
    return f"{name.removesuffix(suffix)}/{spec.binary_name}"


def _archive_selection(
    manifest_path: Path, target_triple: str, distrib_dir: Path | None = None
) -> tuple[Path, dict[str, str], str]:
    manifest = _json_file(manifest_path, MAX_JSON_BYTES, "cargo-dist manifest")
    if manifest.get("dist_version") != DIST_VERSION:
        raise EvidenceError(f"cargo-dist manifest must have dist_version {DIST_VERSION!r}")
    artifacts = manifest.get("artifacts")
    if not isinstance(artifacts, dict):
        raise EvidenceError("cargo-dist manifest artifacts must be an object")
    specs = [spec for spec in PLATFORMS.values() if spec.target_triple == target_triple]
    if len(specs) != 1:
        raise EvidenceError(f"unsupported scientific evidence target {target_triple!r}")
    spec = specs[0]
    matches = []
    for artifact_id, artifact in artifacts.items():
        if not isinstance(artifact_id, str) or not isinstance(artifact, dict):
            raise EvidenceError("cargo-dist artifact entries must be named objects")
        assets = artifact.get("assets")
        if artifact.get("kind") != "executable-zip" or artifact.get("target_triples") != [target_triple]:
            continue
        if not isinstance(assets, list):
            raise EvidenceError(f"cargo-dist artifact {artifact_id!r} assets must be an array")
        executables = [
            asset
            for asset in assets
            if isinstance(asset, dict)
            and asset.get("kind") == "executable"
            and asset.get("name") == "sema"
            and asset.get("path") == spec.binary_name
        ]
        if len(executables) == 1:
            matches.append((artifact_id, artifact))
    if len(matches) != 1:
        raise EvidenceError("manifest must select exactly one Sema CLI executable archive")
    artifact_id, artifact = matches[0]
    name, checksums = artifact.get("name"), artifact.get("checksums")
    if (
        not isinstance(name, str)
        or not name
        or "/" in name
        or "\\" in name
        or not isinstance(checksums, dict)
    ):
        raise EvidenceError(f"cargo-dist artifact {artifact_id!r} has invalid file metadata")
    digest = checksums.get("sha256")
    if not isinstance(digest, str) or len(digest) != 64 or any(
        character not in "0123456789abcdef" for character in digest
    ):
        raise EvidenceError(f"cargo-dist artifact {artifact_id!r} lacks a strict SHA-256")
    # cargo-dist 0.32.0 records no per-artifact path; upload_files names every
    # file the build wrote, as an absolute path under the project's target/distrib.
    uploads = manifest.get("upload_files")
    if not isinstance(uploads, list) or not all(isinstance(entry, str) and entry for entry in uploads):
        raise EvidenceError("cargo-dist manifest upload_files must be an array of paths")
    located = [entry for entry in uploads if Path(entry).name == name]
    if len(located) != 1:
        raise EvidenceError(f"cargo-dist artifact {artifact_id!r} must be listed exactly once in upload_files")
    distrib_root = (distrib_dir or manifest_path.resolve().parent / "target" / "distrib").resolve()
    archive_path = Path(located[0])
    if not archive_path.is_absolute() or ".." in archive_path.parts:
        raise EvidenceError(f"cargo-dist artifact {artifact_id!r} has an unsafe local path")
    if archive_path.resolve().parent != distrib_root:
        raise EvidenceError(
            f"cargo-dist artifact {artifact_id!r} must be directly under target/distrib"
        )
    archive_type = _archive_type(name)
    member = _expected_archive_member(name, spec)
    return archive_path, {"name": name, "sha256": digest, "member": member}, archive_type


def _extract_archive(
    archive_path: Path,
    archive_identity: dict[str, str],
    archive_type: str,
    output: Path,
) -> None:
    info = archive_path.lstat()
    if stat.S_ISLNK(info.st_mode) or not stat.S_ISREG(info.st_mode):
        raise EvidenceError("cargo-dist archive must be a regular non-symlink file")
    if info.st_size <= 0 or info.st_size > MAX_ARCHIVE_BYTES:
        raise EvidenceError(f"cargo-dist archive size must be in 1..={MAX_ARCHIVE_BYTES} bytes")
    with tempfile.TemporaryFile("w+b") as snapshot:
        with archive_path.open("rb") as archive:
            opened = os.fstat(archive.fileno())
            if (opened.st_dev, opened.st_ino, opened.st_size) != (
                info.st_dev,
                info.st_ino,
                info.st_size,
            ):
                raise EvidenceError("cargo-dist archive changed while being opened")
            digest = hashlib.sha256()
            copied = 0
            while chunk := archive.read(IO_CHUNK_BYTES):
                copied += len(chunk)
                if copied > info.st_size or copied > MAX_ARCHIVE_BYTES:
                    raise EvidenceError("cargo-dist archive changed while being copied")
                digest.update(chunk)
                snapshot.write(chunk)
            if copied != info.st_size:
                raise EvidenceError("cargo-dist archive changed while being copied")
        if digest.hexdigest() != archive_identity["sha256"]:
            raise EvidenceError("cargo-dist archive SHA-256 mismatch")
        snapshot.flush()
        snapshot.seek(0)
        if archive_type == "zip":
            _zip_binary(snapshot, archive_identity["member"], output)
        else:
            _tar_binary(
                snapshot,
                archive_type,
                archive_identity["member"],
                output,
                info.st_size,
            )


def extract_packaged_binary(
    *,
    manifest_path: Path,
    target_triple: str,
    output: Path,
    metadata_path: Path | None = None,
    distrib_dir: Path | None = None,
) -> dict[str, Any]:
    metadata_path = metadata_path or output.with_name(f"{output.name}.archive.json")
    if manifest_path.absolute() == output.absolute():
        raise EvidenceError("output must not replace the cargo-dist manifest")
    if metadata_path.absolute() in {manifest_path.absolute(), output.absolute()}:
        raise EvidenceError("archive metadata must have a distinct output path")
    complete = False
    protect_output = False
    protect_metadata = False
    try:
        archive_path, archive_identity, archive_type = _archive_selection(manifest_path, target_triple, distrib_dir)
        if archive_path.absolute() == output.absolute():
            protect_output = True
            raise EvidenceError("output must not replace the cargo-dist archive")
        if archive_path.absolute() == metadata_path.absolute():
            protect_metadata = True
            raise EvidenceError("archive metadata must not replace the cargo-dist archive")
        _unlink_output(output)
        _unlink_output(metadata_path)
        try:
            _extract_archive(archive_path, archive_identity, archive_type, output)
        except (OSError, tarfile.TarError, zipfile.BadZipFile, EOFError) as exc:
            raise EvidenceError(f"cannot validate cargo-dist archive: {exc}") from exc
        metadata = {
            "schema": EXTRACTION_SCHEMA,
            "target_triple": target_triple,
            "archive": archive_identity,
            "binary_sha256": _sha256(_bounded_file(output, MAX_BINARY_BYTES, "extracted binary")),
        }
        _write_atomic(metadata_path, _canonical_json(metadata))
        complete = True
        return metadata
    finally:
        if not complete:
            if not protect_output:
                _unlink_output(output)
            if not protect_metadata:
                _unlink_output(metadata_path)


def _bounded_process(
    command: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
    timeout_seconds: float,
    label: str,
    output_limit: int,
) -> tuple[int, bytes, bytes]:
    try:
        process = subprocess.Popen(
            command,
            cwd=cwd,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
        )
    except OSError as exc:
        raise EvidenceError(f"{label}: subprocess failed: {exc}") from exc
    assert process.stdout is not None and process.stderr is not None
    outputs = [bytearray(), bytearray()]
    lock = threading.Lock()
    exceeded = threading.Event()
    read_errors = []

    def drain(stream: BinaryIO, output: bytearray) -> None:
        try:
            while chunk := stream.read(64 * 1024):
                with lock:
                    if sum(map(len, outputs)) + len(chunk) > output_limit:
                        exceeded.set()
                        process.kill()
                        return
                    output.extend(chunk)
        except OSError as exc:
            read_errors.append(exc)
            process.kill()

    readers = [
        threading.Thread(target=drain, args=(process.stdout, outputs[0]), daemon=True),
        threading.Thread(target=drain, args=(process.stderr, outputs[1]), daemon=True),
    ]
    for reader in readers:
        reader.start()
    timed_out = False
    try:
        process.wait(timeout=timeout_seconds)
    except subprocess.TimeoutExpired:
        timed_out = True
        process.kill()
        process.wait()
    for reader in readers:
        reader.join()
    process.stdout.close()
    process.stderr.close()
    if timed_out:
        raise EvidenceError(f"{label}: subprocess timed out after {timeout_seconds} seconds")
    if exceeded.is_set():
        raise EvidenceError(f"{label}: subprocess output exceeds {output_limit} bytes")
    if read_errors:
        raise EvidenceError(f"{label}: cannot capture subprocess output: {read_errors[0]}")
    return process.returncode, bytes(outputs[0]), bytes(outputs[1])


def _run_bytes(
    command: list[str],
    *,
    cwd: Path,
    env: dict[str, str],
    timeout_seconds: float,
    label: str,
) -> tuple[int, str, str, int]:
    started = time.monotonic_ns()
    code, stdout_bytes, stderr_bytes = _bounded_process(
        command,
        cwd=cwd,
        env=env,
        timeout_seconds=timeout_seconds,
        label=label,
        output_limit=MAX_OUTPUT_BYTES,
    )
    if len(stdout_bytes) + len(stderr_bytes) > MAX_OUTPUT_BYTES:
        raise EvidenceError(f"{label}: subprocess output exceeds {MAX_OUTPUT_BYTES} bytes")
    try:
        stdout = stdout_bytes.decode("utf-8")
        stderr = stderr_bytes.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise EvidenceError(f"{label}: subprocess output is not UTF-8") from exc
    elapsed_ms = (time.monotonic_ns() - started) // 1_000_000
    return code, stdout, stderr, elapsed_ms


def _git(root: Path, *arguments: str) -> bytes:
    label = f"git {' '.join(arguments)}"
    code, stdout, stderr_bytes = _bounded_process(
        ["git", *arguments],
        cwd=root,
        env=os.environ.copy(),
        timeout_seconds=10.0,
        label=label,
        output_limit=MAX_GIT_BYTES,
    )
    if code != 0:
        stderr = stderr_bytes[:MAX_OUTPUT_BYTES].decode("utf-8", errors="replace")
        raise EvidenceError(f"git {' '.join(arguments)} failed: {stderr.strip()}")
    if len(stdout) > MAX_GIT_BYTES:
        raise EvidenceError(f"git {' '.join(arguments)} output exceeds {MAX_GIT_BYTES} bytes")
    return stdout


def _checkout_identity(root: Path) -> dict[str, str]:
    root = root.resolve()
    if _git(root, "status", "--porcelain=v1", "--untracked-files=no"):
        raise EvidenceError("tracked checkout must be clean")
    commit = _git(root, "rev-parse", "--verify", "HEAD").decode().strip()
    if len(commit) not in {40, 64} or any(character not in "0123456789abcdef" for character in commit):
        raise EvidenceError("git HEAD must be a lowercase 40- or 64-digit hash")
    tree = _git(root, "ls-tree", "-r", "-z", "--full-tree", "HEAD")
    tool = root / "scripts" / TOOL_PATH.name
    tool_bytes = _bounded_file(tool, MAX_JSON_BYTES, "evidence tool")
    if tool_bytes != _bounded_file(TOOL_PATH, MAX_JSON_BYTES, "running evidence tool"):
        raise EvidenceError("evidence tool must execute from the validated checkout")
    return {
        "commit_sha": commit,
        "tree_sha256": _sha256(tree),
        "source_sha256": _sha256(_canonical_json(WORKLOAD)),
        "protocol_sha256": _sha256(_canonical_json(PROTOCOL)),
        "test_sha256": _sha256(tool_bytes),
    }


def _workspace_version(root: Path) -> str:
    try:
        document = tomllib.loads(
            _bounded_file(root.resolve() / "Cargo.toml", MAX_JSON_BYTES, "workspace Cargo.toml").decode(
                "utf-8"
            )
        )
        version = document["workspace"]["package"]["version"]
    except (UnicodeDecodeError, tomllib.TOMLDecodeError, KeyError, TypeError) as exc:
        raise EvidenceError(f"cannot read exact workspace package version: {exc}") from exc
    if not isinstance(version, str) or not version:
        raise EvidenceError("workspace package version must be a nonempty string")
    return version


def _default_host_probe() -> tuple[str, str]:
    return host_platform.system().lower(), host_platform.machine().lower()


def _assert_native(platform_name: str, target_triple: str, probe: HostProbe) -> PlatformSpec:
    if platform_name not in PLATFORMS:
        raise EvidenceError(f"unknown platform {platform_name!r}")
    spec = PLATFORMS[platform_name]
    if target_triple != spec.target_triple:
        raise EvidenceError(
            f"{platform_name}: expected target {spec.target_triple}"
        )
    system, machine = probe()
    if not isinstance(system, str) or not isinstance(machine, str):
        raise EvidenceError(f"{platform_name}: host probe must return strings")
    system, machine = system.lower(), machine.lower()
    if system != spec.system or machine not in spec.machines:
        raise EvidenceError(
            f"{platform_name}: native host required, got {system}/{machine}"
        )
    return spec


def _validate_executor(value: Any, spec: PlatformSpec) -> dict[str, Any]:
    executor = _exact_fields(value, {"provenance", "host", "tools", "github"}, "executor")
    provenance = _exact_fields(executor["provenance"], {"kind", "id", "environment", "physical_architecture", "basis"}, "executor provenance")
    if any(not isinstance(item, str) or not item.strip() or len(item) > 8192 for item in provenance.values()):
        raise EvidenceError("executor provenance requires bounded nonempty strings")
    if provenance["kind"] not in {"local", "github-actions"}:
        raise EvidenceError("executor kind must be local or github-actions")
    if provenance["environment"] not in {"physical", "native-vm"}:
        raise EvidenceError("native physical or same-ISA VM evidence required; unknown/emulated execution is incomplete")
    architecture = "arm64" if spec.system == "darwin" else "x86_64"
    if provenance["physical_architecture"] != architecture:
        raise EvidenceError("physical architecture does not match native qualification platform")
    host = _exact_fields(executor["host"], {"system", "release", "version", "machine", "os_version", "libc"}, "executor host")
    if any(not isinstance(item, str) or len(item) > 8192 for item in host.values()):
        raise EvidenceError("executor host fields must be bounded strings")
    if not host["release"] or not host["version"] or not host["os_version"]:
        raise EvidenceError("actual OS release/version are required")
    if host["system"] != spec.system or host["machine"] not in spec.machines:
        raise EvidenceError("executor native host mismatch")
    if spec.system == "linux" and host["libc"] != "glibc":
        raise EvidenceError("Linux qualification requires native GNU/glibc")
    tools = _exact_fields(executor["tools"], {"rustc", "cargo"}, "executor tools")
    for name, tool in tools.items():
        _exact_fields(tool, {"path", "binary_sha256", "version_stdout", "version_stderr"}, f"executor {name}")
        if any(not isinstance(item, str) for item in tool.values()) or not tool["path"]:
            raise EvidenceError(f"executor {name}: invalid tool identity")
        if not re.fullmatch(r"[0-9a-f]{64}", tool["binary_sha256"]):
            raise EvidenceError(f"executor {name}: invalid binary digest")
        if not tool["version_stdout"].startswith(f"{name} {PROTOCOL['toolchain'][name]} "):
            raise EvidenceError(f"executor {name}: wrong pinned version")
    if f"host: {spec.target_triple}" not in tools["rustc"]["version_stdout"].splitlines():
        raise EvidenceError("native rustc host target mismatch")
    github = executor["github"]
    if provenance["kind"] == "local":
        if github is not None:
            raise EvidenceError("local executor must not claim GitHub execution")
    else:
        _exact_fields(github, {"server_url", "repository", "run_id", "run_attempt", "job", "runner_name", "runner_os", "runner_arch"}, "GitHub executor")
        if any(not isinstance(item, str) or not item.strip() for item in github.values()):
            raise EvidenceError("GitHub executor context must be complete")
        if github["runner_os"] != {"darwin": "macOS", "linux": "Linux", "windows": "Windows"}[spec.system] or github["runner_arch"] != {"arm64": "ARM64", "x86_64": "X64"}[architecture]:
            raise EvidenceError("GitHub executor context contradicts native host")
    return executor


def _resolve_rust_tool(path: Path, name: str, timeout_seconds: float) -> Path:
    """Resolve normal rustup symlink, hardlink, and copied proxies to tool bytes."""
    invocation = path.absolute()
    executable = invocation.resolve(strict=True)
    suffix = ".exe" if invocation.suffix.lower() == ".exe" else ""
    sibling = invocation.with_name(f"rustup{suffix}")
    launcher = executable if executable.stem.lower() == "rustup" else None
    if launcher is None and sibling.is_file():
        if os.path.samefile(executable, sibling) or _sha256(
            _bounded_file(executable, MAX_BINARY_BYTES, f"{name} executable")
        ) == _sha256(_bounded_file(sibling.resolve(), MAX_BINARY_BYTES, "rustup launcher")):
            launcher = sibling.resolve(strict=True)
    if launcher is None:
        return executable
    code, stdout, stderr, _ = _run_bytes(
        [str(launcher), "which", name], cwd=invocation.parent,
        env=os.environ.copy(), timeout_seconds=timeout_seconds,
        label=f"{name} rustup toolchain resolution",
    )
    lines = stdout.splitlines()
    if code != 0 or len(lines) != 1 or not lines[0].strip():
        raise EvidenceError(f"{name}: cannot resolve rustup toolchain executable: {stderr.strip()}")
    selected = Path(lines[0].strip())
    if not selected.is_absolute():
        raise EvidenceError(f"{name}: rustup selected executable must be an absolute path")
    selected = selected.resolve(strict=True)
    if selected.stem.lower() == "rustup" or os.path.samefile(selected, launcher) or _sha256(
        _bounded_file(selected, MAX_BINARY_BYTES, f"selected {name} executable")
    ) == _sha256(_bounded_file(launcher, MAX_BINARY_BYTES, "rustup launcher")):
        raise EvidenceError(f"{name}: rustup resolution returned a launcher, not a toolchain executable")
    return selected


def _executor_identity(provenance_path: Path, rustc: Path, cargo: Path, spec: PlatformSpec, timeout_seconds: float) -> dict[str, Any]:
    provenance = _json_file(provenance_path, MAX_JSON_BYTES, "executor provenance")
    # This explicit administrator declaration supplies backing-host provenance;
    # user-space architecture probes cannot certify the absence of a hidden emulator.
    system, machine = _default_host_probe()
    if any(os.environ.get(key) for key in ("WINEPREFIX", "WINELOADERNOEXEC", "QEMU_CPU", "QEMU_LD_PREFIX")):
        raise EvidenceError("known emulation/Wine environment cannot qualify natively")
    if system == "darwin":
        code, stdout, _stderr, _ = _run_bytes(["/usr/sbin/sysctl", "-n", "sysctl.proc_translated"], cwd=provenance_path.resolve().parent, env=os.environ.copy(), timeout_seconds=timeout_seconds, label="translation probe")
        if code == 0 and stdout.strip() != "0":
            raise EvidenceError("translated macOS process cannot qualify natively")
    if system == "windows":
        import ctypes
        if hasattr(ctypes.WinDLL("ntdll"), "wine_get_version"):
            raise EvidenceError("Wine cannot qualify as native Windows")
        native_arch = os.environ.get("PROCESSOR_ARCHITEW6432", os.environ.get("PROCESSOR_ARCHITECTURE", "")).lower()
        if native_arch != "amd64":
            raise EvidenceError("Windows requires a native x86_64 backing host")
    host = {
        "system": system, "release": host_platform.release(), "version": host_platform.version(),
        "machine": machine, "os_version": host_platform.mac_ver()[0] if system == "darwin" else host_platform.version(),
        "libc": host_platform.libc_ver()[0] if system == "linux" else "",
    }
    tools = {}
    for name, path in (("rustc", rustc), ("cargo", cargo)):
        executable = _resolve_rust_tool(path, name, timeout_seconds)
        before = _sha256(_bounded_file(executable, MAX_BINARY_BYTES, f"{name} executable"))
        code, stdout, stderr, _ = _run_bytes([str(executable), "--version", "--verbose"], cwd=executable.parent, env=os.environ.copy(), timeout_seconds=timeout_seconds, label=f"{name} identity")
        after = _sha256(_bounded_file(executable, MAX_BINARY_BYTES, f"{name} executable"))
        if code != 0 or before != after:
            raise EvidenceError(f"{name} identity failed or executable changed")
        tools[name] = {"path": str(executable), "binary_sha256": before, "version_stdout": stdout, "version_stderr": stderr}
    github = None
    if provenance.get("kind") == "github-actions":
        if os.environ.get("GITHUB_ACTIONS") != "true":
            raise EvidenceError("GitHub executor provenance requires actual Actions context")
        github = {key: os.environ.get(variable, "") for key, variable in (
            ("server_url", "GITHUB_SERVER_URL"), ("repository", "GITHUB_REPOSITORY"),
            ("run_id", "GITHUB_RUN_ID"), ("run_attempt", "GITHUB_RUN_ATTEMPT"), ("job", "GITHUB_JOB"),
            ("runner_name", "RUNNER_NAME"), ("runner_os", "RUNNER_OS"), ("runner_arch", "RUNNER_ARCH"),
        )}
    return _validate_executor({"provenance": provenance, "host": host, "tools": tools, "github": github}, spec)


def _default_binary_probe(path: Path, spec: PlatformSpec) -> None:
    with path.open("rb") as handle:
        header = handle.read(4096)
    if spec.binary_format == "elf-x86_64":
        valid = (
            len(header) >= 20
            and header[:6] == b"\x7fELF\x02\x01"
            and int.from_bytes(header[18:20], "little") == 0x3E
        )
    elif spec.binary_format == "macho-arm64":
        valid = (
            len(header) >= 8
            and header[:4] == b"\xcf\xfa\xed\xfe"
            and int.from_bytes(header[4:8], "little") == 0x0100000C
        )
    else:
        offset = int.from_bytes(header[60:64], "little") if len(header) >= 64 else -1
        valid = (
            header[:2] == b"MZ"
            and 0 <= offset <= len(header) - 6
            and header[offset : offset + 4] == b"PE\0\0"
            and int.from_bytes(header[offset + 4 : offset + 6], "little") == 0x8664
        )
    if not valid:
        raise EvidenceError(f"binary is not strict {spec.binary_format}: {path}")


def _validate_archive_identity(value: Any, label: str) -> dict[str, str]:
    archive = _exact_fields(value, ARCHIVE_FIELDS, label)
    if (
        not isinstance(archive["name"], str)
        or PurePath(archive["name"]).name != archive["name"]
        or not isinstance(archive["member"], str)
        or not archive["member"]
    ):
        raise EvidenceError(f"{label}: unsafe archive names")
    _archive_type(archive["name"])
    value = archive["sha256"]
    if not isinstance(value, str) or len(value) != 64 or any(
        character not in "0123456789abcdef" for character in value
    ):
        raise EvidenceError(f"{label}: sha256 is not lowercase SHA-256")
    return archive


def _archive_metadata(path: Path, spec: PlatformSpec) -> dict[str, Any]:
    metadata = _exact_fields(
        _json_file(path, MAX_JSON_BYTES, "archive extraction metadata"),
        EXTRACTION_FIELDS,
        "archive extraction metadata",
    )
    if metadata["schema"] != EXTRACTION_SCHEMA or metadata["target_triple"] != spec.target_triple:
        raise EvidenceError("archive extraction metadata schema or target mismatch")
    archive = _validate_archive_identity(
        metadata["archive"], "archive extraction metadata archive"
    )
    if archive["member"] != _expected_archive_member(archive["name"], spec):
        raise EvidenceError("archive extraction metadata member does not match target")
    binary_sha256 = metadata["binary_sha256"]
    if not isinstance(binary_sha256, str) or len(binary_sha256) != 64 or any(
        character not in "0123456789abcdef" for character in binary_sha256
    ):
        raise EvidenceError("archive extraction metadata binary_sha256 is not SHA-256")
    return metadata


@contextmanager
def _binary_snapshot(
    path: Path, spec: PlatformSpec, probe: BinaryProbe
) -> Iterator[tuple[Path, str]]:
    if path.name != spec.binary_name:
        raise EvidenceError(f"packaged binary must be named exactly {spec.binary_name!r}")
    info = path.lstat()
    if stat.S_ISLNK(info.st_mode) or not stat.S_ISREG(info.st_mode):
        raise EvidenceError(f"packaged binary must be a regular non-symlink file: {path}")
    if info.st_size <= 0 or info.st_size > MAX_BINARY_BYTES:
        raise EvidenceError(f"packaged binary size must be in 1..={MAX_BINARY_BYTES} bytes")
    if os.name != "nt" and not os.access(path, os.X_OK):
        raise EvidenceError(f"packaged binary is not executable: {path}")
    with tempfile.TemporaryDirectory(prefix="sema-binary-snapshot-") as temporary:
        snapshot = Path(temporary) / spec.binary_name
        digest = hashlib.sha256()
        copied = 0
        with path.open("rb") as source, snapshot.open("wb") as target:
            opened = os.fstat(source.fileno())
            if (opened.st_dev, opened.st_ino, opened.st_size) != (
                info.st_dev,
                info.st_ino,
                info.st_size,
            ):
                raise EvidenceError("packaged binary changed while being opened")
            while chunk := source.read(IO_CHUNK_BYTES):
                copied += len(chunk)
                if copied > info.st_size or copied > MAX_BINARY_BYTES:
                    raise EvidenceError("packaged binary changed while being copied")
                digest.update(chunk)
                target.write(chunk)
            if copied != info.st_size:
                raise EvidenceError("packaged binary changed while being copied")
            target.flush()
            os.fsync(target.fileno())
        snapshot.chmod(0o755)
        probe(snapshot, spec)
        yield snapshot, digest.hexdigest()


def _binary_identity(path: Path, spec: PlatformSpec, probe: BinaryProbe) -> str:
    with _binary_snapshot(path, spec, probe) as (_snapshot, digest):
        return digest


def _python_binary_probe(path: Path, spec: PlatformSpec) -> None:
    """Python may be universal2; packaged Sema must still be a strict thin binary."""
    if spec.binary_format != "macho-arm64":
        _default_binary_probe(path, spec)
        return
    with path.open("rb") as handle:
        size = os.fstat(handle.fileno()).st_size
        header = handle.read(8)
        formats = {
            b"\xca\xfe\xba\xbe": ("big", 20, 4),
            b"\xbe\xba\xfe\xca": ("little", 20, 4),
            b"\xca\xfe\xba\xbf": ("big", 32, 8),
            b"\xbf\xba\xfe\xca": ("little", 32, 8),
        }
        encoding = formats.get(header[:4])
        if encoding is None:
            _default_binary_probe(path, spec)
            return
        endian, stride, width = encoding
        count = int.from_bytes(header[4:8], endian)
        if len(header) != 8 or not 1 <= count <= 64 or not 0 < size <= MAX_BINARY_BYTES:
            raise EvidenceError("CPython universal Mach-O has invalid architecture table bounds")
        table = handle.read(count * stride)
        table_end = 8 + count * stride
        if len(table) != count * stride:
            raise EvidenceError("CPython universal Mach-O architecture table is truncated")
        ranges = []
        arm64 = False
        for index in range(count):
            entry = table[index * stride : (index + 1) * stride]
            cpu = int.from_bytes(entry[:4], endian)
            offset = int.from_bytes(entry[8 : 8 + width], endian)
            length = int.from_bytes(entry[8 + width : 8 + 2 * width], endian)
            alignment = int.from_bytes(entry[8 + 2 * width : 12 + 2 * width], endian)
            if (
                offset < table_end or length < 8 or offset + length > size
                or alignment > 63 or offset % (1 << alignment)
                or any(offset < end and start < offset + length for start, end in ranges)
                or (width == 8 and entry[28:32] != b"\0" * 4)
            ):
                raise EvidenceError("CPython universal Mach-O has invalid or overlapping slice bounds")
            ranges.append((offset, offset + length))
            if cpu == 0x0100000C:
                handle.seek(offset)
                slice_header = handle.read(8)
                if length < 32 or slice_header[:4] != b"\xcf\xfa\xed\xfe" or int.from_bytes(slice_header[4:8], "little") != cpu:
                    raise EvidenceError("CPython universal Mach-O ARM64 slice header is invalid")
                arm64 = True
        if not arm64:
            raise EvidenceError("CPython universal Mach-O has no native ARM64 slice")


def _default_python_probe(path: Path, spec: PlatformSpec, timeout_seconds: float) -> dict[str, str]:
    _python_binary_probe(path.resolve(), spec)
    script = (
        "import json,platform,sys;"
        "print(json.dumps({'implementation':sys.implementation.name,"
        "'version':'.'.join(map(str,sys.version_info[:3])),"
        "'machine':platform.machine().lower()},sort_keys=True))"
    )
    code, stdout, stderr, _ = _run_bytes(
        [str(path), "-I", "-c", script],
        cwd=path.parent,
        env=os.environ.copy(),
        timeout_seconds=timeout_seconds,
        label="CPython identity",
    )
    if code != 0:
        raise EvidenceError(f"CPython identity failed: {stderr.strip()}")
    try:
        identity = json.loads(stdout)
    except json.JSONDecodeError as exc:
        raise EvidenceError(f"CPython identity returned invalid JSON: {exc}") from exc
    _exact_fields(identity, {"implementation", "version", "machine"}, "CPython identity")
    identity["binary_sha256"] = _sha256(
        _bounded_file(path.resolve(), MAX_BINARY_BYTES, "CPython executable")
    )
    return identity


def _python_identity(
    path: Path, spec: PlatformSpec, timeout_seconds: float, probe: PythonProbe
) -> dict[str, str]:
    identity = _exact_fields(
        probe(path, spec, timeout_seconds), PYTHON_FIELDS, "CPython identity"
    )
    if identity["implementation"] != "cpython" or identity["version"] != "3.12.12":
        raise EvidenceError("scientific evidence requires exact CPython 3.12.12")
    machine = identity["machine"]
    if not isinstance(machine, str) or machine.lower() not in spec.machines:
        raise EvidenceError(f"CPython is not native for {spec.target_triple}")
    binary_sha256 = identity["binary_sha256"]
    if not isinstance(binary_sha256, str) or len(binary_sha256) != 64 or any(
        character not in "0123456789abcdef" for character in binary_sha256
    ):
        raise EvidenceError("CPython binary_sha256 must be lowercase SHA-256")
    return dict(identity)


def _project(workload: str, name: str, parent: Path) -> Path:
    root = parent / name
    for relative, content in WORKLOAD[workload].items():
        path = root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")
    return root


def _rejection_identity(
    case_id: str,
    code: int,
    stdout: str,
    stderr: str,
    rejection: dict[str, str],
) -> dict[str, str]:
    forbidden = ("panicked at", "stack backtrace", "rust_backtrace", "thread '", "panic:")
    terminal = [line for line in stderr.splitlines() if line.startswith("[sema] run failed: ")]
    packet = re.findall(r"## Error\n\n\*\*([A-Za-z][A-Za-z0-9_]*)\*\* — (.+?) \[main\.sema:[^\n]+\]", stderr)
    if (
        type(code) is not int or code != 1 or stdout != ""
        or set(rejection) != {"kind", "stage"}
        or "[sema] uncaught error — self-repair packet:" not in stderr
        or len(terminal) != 1 or len(packet) != 1
        or any(marker in (stdout + stderr).lower() for marker in forbidden)
    ):
        raise EvidenceError(f"{case_id}: rejection output is not the exact safe structure")
    kind, message = packet[0]
    identity = {"kind": kind, "stage": "runtime-self-repair", "message": message, "output": "stderr"}
    if (identity["kind"] != rejection["kind"] or identity["stage"] != rejection["stage"]
            or not terminal[0].startswith(f"[sema] run failed: {kind}: {message} [main.sema:")):
        raise EvidenceError(f"{case_id}: rejection typed kind/stage mismatch")
    return identity

def _case(
    case_id: str,
    binary: Path,
    project: Path,
    python: Path,
    *,
    vm: bool,
    timeout_seconds: float,
    expected_stdout: str | None = None,
    rejection: dict[str, str] | None = None,
) -> dict[str, Any]:
    env = os.environ.copy()
    for key in ("SEMA_POLICY_ENDPOINT", "SEMA_POLICY_SNAPSHOT", "SEMA_POSTURE"):
        env.pop(key, None)
    env["SEMA_STRICT"] = "1"
    env["SEMA_PYTHON"] = str(python)
    if vm:
        env["SEMA_VM"] = "1"
    else:
        env.pop("SEMA_VM", None)
    code, stdout, stderr, elapsed_ms = _run_bytes(
        [str(binary), "run", str(project)],
        cwd=project,
        env=env,
        timeout_seconds=timeout_seconds,
        label=case_id,
    )
    if expected_stdout is not None and (code != 0 or stdout != expected_stdout):
        raise EvidenceError(
            f"{case_id}: expected exit 0 and exact stdout {expected_stdout!r}, "
            f"got {code}/{stdout!r}/{stderr!r}"
        )
    error = None
    if rejection is not None:
        error = _rejection_identity(case_id, code, stdout, stderr, rejection)
    return {
        "id": case_id,
        "result": "PASS",
        "exit_code": code,
        "stdout": stdout,
        "stderr": stderr,
        "elapsed_ms": elapsed_ms,
        "error": error,
    }


def _execute_protocol(
    binary: Path, python: Path, timeout_seconds: float, workspace_version: str
) -> list[dict[str, Any]]:
    cases = []
    env = os.environ.copy()
    code, stdout, stderr, elapsed_ms = _run_bytes(
        [str(binary), "--version"],
        cwd=binary.parent,
        env=env,
        timeout_seconds=timeout_seconds,
        label="version",
    )
    if code != 0 or stdout != f"sema {workspace_version}\n" or stderr != "":
        raise EvidenceError(f"version: packaged binary identity failed: {code}/{stdout!r}/{stderr!r}")
    cases.append(
        {
            "id": "version",
            "result": "PASS",
            "exit_code": code,
            "stdout": stdout,
            "stderr": stderr,
            "elapsed_ms": elapsed_ms,
            "error": None,
        }
    )
    with tempfile.TemporaryDirectory(prefix="sema-modular-evidence-") as temporary:
        temporary_path = Path(temporary)
        for engine, vm in (("tree", False), ("vm", True)):
            cases.append(
                _case(
                    f"success.{engine}",
                    binary,
                    _project("success", f"success-{engine}", temporary_path),
                    python,
                    vm=vm,
                    timeout_seconds=timeout_seconds,
                    expected_stdout=PROTOCOL["success"]["stdout"],
                )
            )
        for rejection, expected_error in PROTOCOL["rejections"].items():
            for engine, vm in (("tree", False), ("vm", True)):
                project = temporary_path / f"reject-{rejection}-{engine}"
                for relative, content in WORKLOAD[rejection].items():
                    path = project / relative
                    path.parent.mkdir(parents=True, exist_ok=True)
                    path.write_text(content, encoding="utf-8")
                cases.append(
                    _case(
                        f"reject.{rejection}.{engine}",
                        binary,
                        project,
                        python,
                        vm=vm,
                        timeout_seconds=timeout_seconds,
                        rejection=expected_error,
                    )
                )
    if tuple(case["id"] for case in cases) != CASE_IDS:
        raise EvidenceError("protocol case order drifted")
    return cases


def create_shard(
    *,
    root: Path,
    binary: Path,
    python: Path,
    platform_name: str,
    executor_provenance: Path,
    rustc: Path,
    cargo: Path,
    target_triple: str,
    output: Path,
    report_path: Path,
    archive_metadata_path: Path,
    host_probe: HostProbe = _default_host_probe,
    binary_probe: BinaryProbe = _default_binary_probe,
    python_probe: PythonProbe = _default_python_probe,
    executor_probe: Callable[..., dict[str, Any]] | None = None,
    timeout_seconds: float = SUBPROCESS_TIMEOUT_SECONDS,
) -> dict[str, Any]:
    _unlink_output(output)
    _unlink_output(report_path)
    complete = False
    try:
        if output.parent.resolve() != report_path.parent.resolve():
            raise EvidenceError("shard and report must share one directory")
        if PurePath(report_path.name).name != report_path.name:
            raise EvidenceError("report must have a basename-only path")
        spec = _assert_native(platform_name, target_triple, host_probe)
        executor = (executor_probe or _executor_identity)(executor_provenance, rustc, cargo, spec, timeout_seconds)
        _validate_executor(executor, spec)
        checkout = _checkout_identity(root)
        workspace_version = _workspace_version(root)
        binary = binary.absolute()
        extraction = _archive_metadata(archive_metadata_path, spec)
        with _binary_snapshot(binary, spec, binary_probe) as (snapshot, binary_sha256):
            if extraction["binary_sha256"] != binary_sha256:
                raise EvidenceError("extracted binary does not match archive metadata")
            python_identity = _python_identity(python.resolve(), spec, timeout_seconds, python_probe)
            cases = _execute_protocol(
                snapshot, python.resolve(), timeout_seconds, workspace_version
            )
        report = {
            "schema": REPORT_SCHEMA,
            "operation_id": OPERATION_ID,
            "result": "PASS",
            "commit_sha": checkout["commit_sha"],
            "platform": platform_name,
            "executor": executor,
            "target_triple": target_triple,
            "binary_sha256": binary_sha256,
            "archive": extraction["archive"],
            "python": python_identity,
            "cases": cases,
        }
        report_bytes = _canonical_json(report)
        _write_atomic(report_path, report_bytes)
        shard = {
            "schema": SHARD_SCHEMA,
            "operation_id": OPERATION_ID,
            "result": "PASS",
            **checkout,
            "platform": platform_name,
            "executor": executor,
            "target_triple": target_triple,
            "binary_sha256": binary_sha256,
            "archive": extraction["archive"],
            "report": report_path.name,
            "report_sha256": _sha256(report_bytes),
        }
        _write_atomic(output, _canonical_json(shard))
        complete = True
        return shard
    finally:
        if not complete:
            _unlink_output(output)
            _unlink_output(report_path)


def _validate_report(
    shard_path: Path,
    shard: dict[str, Any],
    expected: dict[str, Any],
    workspace_version: str,
) -> tuple[dict[str, Any], bytes]:
    report_name = shard["report"]
    if not isinstance(report_name, str) or PurePath(report_name).name != report_name:
        raise EvidenceError(f"{shard_path}: report must be a basename-only path")
    report_path = shard_path.parent / report_name
    raw = _bounded_file(report_path, MAX_REPORT_BYTES, "raw report")
    if _sha256(raw) != shard["report_sha256"]:
        raise EvidenceError(f"{shard_path}: raw report digest mismatch")
    return _validate_report_bytes(raw, expected, workspace_version, str(shard_path))


def _validate_report_bytes(raw: bytes, expected: dict[str, Any], workspace_version: str, shard_path: str) -> tuple[dict[str, Any], bytes]:
    try:
        report = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise EvidenceError(f"{shard_path}: invalid raw report JSON: {exc}") from exc
    _exact_fields(report, REPORT_FIELDS, "raw report")
    if report["schema"] != REPORT_SCHEMA:
        raise EvidenceError(f"{shard_path}: wrong raw report schema")
    for field in (
        "operation_id",
        "result",
        "commit_sha",
        "platform",
        "executor",
        "target_triple",
        "binary_sha256",
        "archive",
    ):
        if report[field] != expected[field]:
            raise EvidenceError(f"{shard_path}: raw report {field} mismatch")
    _exact_fields(report["python"], PYTHON_FIELDS, "raw report python")
    if report["python"]["implementation"] != "cpython" or report["python"]["version"] != "3.12.12":
        raise EvidenceError(f"{shard_path}: raw report does not prove CPython 3.12.12")
    spec = PLATFORMS[expected["platform"]]
    _validate_executor(report["executor"], spec)
    machine = report["python"]["machine"]
    if not isinstance(machine, str) or machine.lower() not in spec.machines:
        raise EvidenceError(f"{shard_path}: raw report CPython architecture mismatch")
    python_hash = report["python"]["binary_sha256"]
    if not isinstance(python_hash, str) or len(python_hash) != 64 or any(
        character not in "0123456789abcdef" for character in python_hash
    ):
        raise EvidenceError(f"{shard_path}: raw report CPython hash is invalid")
    cases = report["cases"]
    if not isinstance(cases, list) or tuple(
        case.get("id") if isinstance(case, dict) else None for case in cases
    ) != CASE_IDS:
        raise EvidenceError(f"{shard_path}: raw report cases are incomplete or reordered")
    for case in cases:
        _exact_fields(case, CASE_FIELDS, f"raw report case {case.get('id')}")
        case_id = case["id"]
        if (
            case["result"] != "PASS"
            or type(case["exit_code"]) is not int
            or not isinstance(case["stdout"], str)
            or not isinstance(case["stderr"], str)
            or not isinstance(case["elapsed_ms"], int)
            or isinstance(case["elapsed_ms"], bool)
            or case["elapsed_ms"] < 0
        ):
            raise EvidenceError(f"{shard_path}: raw report contains malformed case")
        if case_id == "version":
            passed = (
                case["exit_code"] == 0
                and case["stdout"] == f"sema {workspace_version}\n"
                and case["stderr"] == ""
                and case["error"] is None
            )
        elif case_id.startswith("success."):
            passed = (
                case["exit_code"] == 0
                and case["stdout"] == PROTOCOL["success"]["stdout"]
                and case["stderr"] == ""
                and case["error"] is None
            )
        else:
            rejection = case_id.split(".")[1]
            try:
                identity = _rejection_identity(
                    case_id,
                    case["exit_code"],
                    case["stdout"],
                    case["stderr"],
                    PROTOCOL["rejections"][rejection],
                )
            except EvidenceError:
                identity = None
            passed = case["error"] == identity and identity is not None
        if not passed:
            raise EvidenceError(f"{shard_path}: raw report phase {case_id} did not pass")
    return report, raw


def merge_shards(
    *,
    root: Path,
    shard_paths: list[Path],
    binaries: dict[str, Path],
    output: Path,
    binary_probe: BinaryProbe = _default_binary_probe,
) -> dict[str, Any]:
    _unlink_output(output)
    report_outputs = {
        platform_name: output.parent / f"{output.stem}.{platform_name}.report.json"
        for platform_name in REQUIRED_PLATFORMS
    }
    for report_output in report_outputs.values():
        _unlink_output(report_output)
    complete = False
    try:
        if len(shard_paths) != len(REQUIRED_PLATFORMS):
            raise EvidenceError(f"merge requires exactly {len(REQUIRED_PLATFORMS)} shards")
        if set(binaries) != set(REQUIRED_PLATFORMS):
            raise EvidenceError(f"binary map must be exactly {list(REQUIRED_PLATFORMS)}")
        checkout = _checkout_identity(root)
        workspace_version = _workspace_version(root)
        shards = []
        reports = {}
        for path in shard_paths:
            shard = _exact_fields(_json_file(path, MAX_JSON_BYTES, "shard"), SHARD_FIELDS, "shard")
            if shard["schema"] != SHARD_SCHEMA or shard["operation_id"] != OPERATION_ID:
                raise EvidenceError(f"{path}: wrong shard schema or operation")
            if shard["result"] != "PASS":
                raise EvidenceError(f"{path}: shard result must be PASS")
            platform_name = shard["platform"]
            if not isinstance(platform_name, str) or platform_name not in PLATFORMS:
                raise EvidenceError(f"{path}: unexpected platform {platform_name!r}")
            spec = PLATFORMS[platform_name]
            if shard["target_triple"] != spec.target_triple:
                raise EvidenceError(f"{path}: target does not match platform policy")
            _validate_executor(shard["executor"], spec)
            archive = _validate_archive_identity(shard["archive"], f"{path}: archive")
            for field, expected in checkout.items():
                if shard[field] != expected:
                    raise EvidenceError(f"{path}: stale or mixed {field}")
            binary_sha256 = _binary_identity(
                binaries[platform_name].absolute(), spec, binary_probe
            )
            if shard["binary_sha256"] != binary_sha256:
                raise EvidenceError(f"{path}: packaged binary digest mismatch")
            expected = {
                "operation_id": OPERATION_ID,
                "result": "PASS",
                "commit_sha": checkout["commit_sha"],
                "platform": platform_name,
                "executor": shard["executor"],
                "target_triple": spec.target_triple,
                "binary_sha256": binary_sha256,
                "archive": archive,
            }
            _report, raw_report = _validate_report(path, shard, expected, workspace_version)
            reports[platform_name] = raw_report
            shards.append(shard)
        platforms = [shard["platform"] for shard in shards]
        if len(set(platforms)) != len(platforms) or set(platforms) != set(REQUIRED_PLATFORMS):
            raise EvidenceError("shards must contain every required platform exactly once")
        for platform_name, raw_report in reports.items():
            _write_atomic(report_outputs[platform_name], raw_report)
        final = {
            "schema": FINAL_SCHEMA,
            "operation_id": OPERATION_ID,
            "result": "PASS",
            **checkout,
            "platforms": [
                {
                    "platform": platform_name,
                    "executor": next(shard["executor"] for shard in shards if shard["platform"] == platform_name),
                    "target_triple": PLATFORMS[platform_name].target_triple,
                    "binary_sha256": next(
                        shard["binary_sha256"]
                        for shard in shards
                        if shard["platform"] == platform_name
                    ),
                    "archive": next(
                        shard["archive"]
                        for shard in shards
                        if shard["platform"] == platform_name
                    ),
                    "report": report_outputs[platform_name].name,
                    "report_sha256": _sha256(reports[platform_name]),
                    "result": "PASS",
                }
                for platform_name in REQUIRED_PLATFORMS
            ],
        }
        candidate = output.parent / f".{output.name}.candidate.json"
        _unlink_output(candidate)
        try:
            _write_atomic(candidate, _canonical_json(final))
            errors = []
            identity = conformance._machine_evidence_identity(
                "release.construct_modular",
                {"path": candidate.name, "operations": [OPERATION_ID]},
                OPERATION_ID,
                list(REQUIRED_PLATFORMS),
                output.parent,
                errors,
                workspace_root=root,
            )
            if errors or identity is None:
                raise EvidenceError(f"canonical scientific validator rejected final v3: {errors}")
            os.replace(candidate, output)
        finally:
            _unlink_output(candidate)
        complete = True
        return final
    finally:
        if not complete:
            _unlink_output(output)
            for report_output in report_outputs.values():
                _unlink_output(report_output)


def _release_document(path: Path, root: Path) -> dict[str, Any]:
    document = _exact_fields(
        _json_file(path, MAX_JSON_BYTES, "final machine evidence"),
        FINAL_FIELDS,
        "final machine evidence",
    )
    if document["schema"] != FINAL_SCHEMA or document["operation_id"] != OPERATION_ID:
        raise EvidenceError("final machine evidence schema or operation mismatch")
    if document["result"] != "PASS":
        raise EvidenceError("final machine evidence result must be PASS")
    checkout = _checkout_identity(root)
    workspace_version = _workspace_version(root)
    for field in ("source_sha256", "tree_sha256", "protocol_sha256", "test_sha256"):
        value = document[field]
        if not isinstance(value, str) or len(value) != 64 or any(
            character not in "0123456789abcdef" for character in value
        ):
            raise EvidenceError(f"final machine evidence {field} is invalid")
        if value != checkout[field]:
            raise EvidenceError(f"final machine evidence is stale for checked-out {field}")
    commit = document["commit_sha"]
    if not isinstance(commit, str) or len(commit) not in {40, 64} or any(
        character not in "0123456789abcdef" for character in commit
    ):
        raise EvidenceError("final machine evidence commit_sha is invalid")
    if commit != checkout["commit_sha"]:
        raise EvidenceError("final machine evidence is stale for checked-out commit_sha")
    platforms = document["platforms"]
    if not isinstance(platforms, list) or len(platforms) != len(REQUIRED_PLATFORMS):
        raise EvidenceError("final machine evidence has an incomplete platform matrix")
    validated = []
    for platform in platforms:
        platform = _exact_fields(platform, FINAL_PLATFORM_FIELDS, "final platform evidence")
        platform_name = platform["platform"]
        if not isinstance(platform_name, str) or platform_name not in PLATFORMS:
            raise EvidenceError(f"final machine evidence has unknown platform {platform_name!r}")
        spec = PLATFORMS[platform_name]
        if (
            platform["target_triple"] != spec.target_triple
            or platform["result"] != "PASS"
        ):
            raise EvidenceError(f"final machine evidence platform policy mismatch: {platform_name}")
        _validate_executor(platform["executor"], spec)
        binary_sha256 = platform["binary_sha256"]
        if not isinstance(binary_sha256, str) or len(binary_sha256) != 64 or any(
            character not in "0123456789abcdef" for character in binary_sha256
        ):
            raise EvidenceError(f"final machine evidence binary hash is invalid: {platform_name}")
        archive = _validate_archive_identity(
            platform["archive"], f"final machine evidence archive {platform_name}"
        )
        if archive["member"] != _expected_archive_member(archive["name"], spec):
            raise EvidenceError(f"final machine evidence archive member mismatch: {platform_name}")
        report_name = platform["report"]
        if not isinstance(report_name, str) or PurePath(report_name).name != report_name:
            raise EvidenceError(f"final machine evidence report path is unsafe: {platform_name}")
        report_sha256 = platform["report_sha256"]
        if not isinstance(report_sha256, str) or len(report_sha256) != 64 or any(
            character not in "0123456789abcdef" for character in report_sha256
        ):
            raise EvidenceError(f"final machine evidence report hash is invalid: {platform_name}")
        expected = {
            "operation_id": OPERATION_ID,
            "result": "PASS",
            "commit_sha": checkout["commit_sha"],
            "platform": platform_name,
            "executor": platform["executor"],
            "target_triple": spec.target_triple,
            "binary_sha256": binary_sha256,
            "archive": archive,
        }
        _validate_report(path, platform, expected, workspace_version)
        validated.append(platform)
    names = [platform["platform"] for platform in validated]
    archives = [platform["archive"]["name"] for platform in validated]
    if set(names) != set(REQUIRED_PLATFORMS) or len(set(names)) != len(names):
        raise EvidenceError("final machine evidence must contain each required platform once")
    if len(set(archives)) != len(archives):
        raise EvidenceError("final machine evidence archives must have unique names")
    return document


def verify_release(
    *,
    root: Path,
    evidence_path: Path,
    artifacts_directory: Path,
    binary_probe: BinaryProbe = _default_binary_probe,
) -> dict[str, Any]:
    directory_info = artifacts_directory.lstat()
    if stat.S_ISLNK(directory_info.st_mode) or not stat.S_ISDIR(directory_info.st_mode):
        raise EvidenceError("release artifacts path must be a non-symlink directory")
    artifacts_directory = artifacts_directory.resolve()
    document = _release_document(evidence_path, root)
    with tempfile.TemporaryDirectory(prefix="sema-release-verification-") as temporary:
        output_root = Path(temporary)
        for platform in document["platforms"]:
            platform_name = platform["platform"]
            spec = PLATFORMS[platform_name]
            archive = platform["archive"]
            archive_path = artifacts_directory / archive["name"]
            if archive_path.parent != artifacts_directory:
                raise EvidenceError(f"release archive escapes artifacts directory: {archive['name']}")
            output_directory = output_root / platform_name
            output_directory.mkdir()
            binary = output_directory / spec.binary_name
            try:
                _extract_archive(archive_path, archive, _archive_type(archive["name"]), binary)
            except (OSError, tarfile.TarError, zipfile.BadZipFile, EOFError) as exc:
                raise EvidenceError(f"cannot verify release archive {archive['name']!r}: {exc}") from exc
            digest = _binary_identity(binary, spec, binary_probe)
            if digest != platform["binary_sha256"]:
                raise EvidenceError(f"release binary digest mismatch: {platform_name}")
    return document


def _binary_arguments(values: list[str]) -> dict[str, Path]:
    binaries = {}
    for value in values:
        platform_name, separator, path = value.partition("=")
        if not separator or not platform_name or not path or platform_name in binaries:
            raise EvidenceError("--binary requires unique PLATFORM=PATH entries")
        binaries[platform_name] = Path(path)
    return binaries


def _parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    extract = commands.add_parser("extract")
    extract.add_argument("--manifest", type=Path, required=True)
    extract.add_argument(
        "--target-triple",
        choices=tuple(spec.target_triple for spec in PLATFORMS.values()),
        required=True,
    )
    extract.add_argument("--out", type=Path, required=True)
    extract.add_argument("--metadata", type=Path, required=True)
    extract.add_argument("--distrib-dir", type=Path, help="directory holding the archives (default: MANIFEST_DIR/target/distrib)")
    shard = commands.add_parser("shard")
    shard.add_argument("--root", type=Path, required=True)
    shard.add_argument("--binary", type=Path, required=True)
    shard.add_argument("--python", type=Path, required=True)
    shard.add_argument("--platform", choices=REQUIRED_PLATFORMS, required=True)
    shard.add_argument("--executor-provenance", type=Path, required=True)
    shard.add_argument("--rustc", type=Path, required=True)
    shard.add_argument("--cargo", type=Path, required=True)
    shard.add_argument("--target-triple", required=True)
    shard.add_argument("--out", type=Path, required=True)
    shard.add_argument("--report", type=Path, required=True)
    shard.add_argument("--archive-metadata", type=Path, required=True)
    merge = commands.add_parser("merge")
    merge.add_argument("--root", type=Path, required=True)
    merge.add_argument("--shard", type=Path, action="append", required=True)
    merge.add_argument("--binary", action="append", required=True)
    merge.add_argument("--out", type=Path, required=True)
    verify = commands.add_parser("verify-release")
    verify.add_argument("--root", type=Path, required=True)
    verify.add_argument("--evidence", type=Path, required=True)
    verify.add_argument("--artifacts-dir", type=Path, required=True)
    return parser


def main() -> int:
    args = _parser().parse_args()
    try:
        if args.command == "extract":
            extract_packaged_binary(
                manifest_path=args.manifest,
                target_triple=args.target_triple,
                output=args.out,
                metadata_path=args.metadata,
                distrib_dir=args.distrib_dir,
            )
        elif args.command == "shard":
            create_shard(
                root=args.root,
                binary=args.binary,
                python=args.python,
                platform_name=args.platform,
                executor_provenance=args.executor_provenance,
                rustc=args.rustc,
                cargo=args.cargo,
                target_triple=args.target_triple,
                output=args.out,
                report_path=args.report,
                archive_metadata_path=args.archive_metadata,
            )
        elif args.command == "merge":
            merge_shards(
                root=args.root,
                shard_paths=args.shard,
                binaries=_binary_arguments(args.binary),
                output=args.out,
            )
        else:
            verify_release(
                root=args.root,
                evidence_path=args.evidence,
                artifacts_directory=args.artifacts_dir,
            )
    except EvidenceError as exc:
        print(f"scientific-machine-evidence: error: {exc}", file=sys.stderr)
        return 1
    print(f"scientific-machine-evidence: {args.command}: PASS")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
