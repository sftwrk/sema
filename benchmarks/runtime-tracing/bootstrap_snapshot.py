#!/usr/bin/env python3
"""Create the private content-addressed runtime benchmark execution snapshot."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess


SCHEMA = "sema.runtime-benchmark-execution-snapshot/v2"
EXCLUDED_PARTS = {
    ".ruff_cache",
    ".sema",
    "__pycache__",
    "results",
    "results-v3",
}
RESULT_EXCLUSIONS = (
    ":(exclude)benchmarks/runtime-tracing/results/**",
    ":(exclude)benchmarks/runtime-tracing/results-v3/**",
)
MAX_FILES = 20_000
MAX_SOURCE_FILE_BYTES = 16 * 1024 * 1024
MAX_SOURCE_TOTAL_BYTES = 64 * 1024 * 1024
MAX_COPY_FILE_BYTES = 128 * 1024 * 1024
MAX_COPY_TOTAL_BYTES = 256 * 1024 * 1024
MAX_COMMAND_BYTES = 64 * 1024 * 1024


def digest(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def guard(path: Path) -> dict[str, int]:
    stat = path.lstat()
    return {
        "device": stat.st_dev,
        "inode": stat.st_ino,
        "mode": stat.st_mode,
        "mtime_ns": stat.st_mtime_ns,
        "size": stat.st_size,
    }


def file_digest(path: Path, max_bytes: int) -> tuple[str, int]:
    value = hashlib.sha256()
    size = 0
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            size += len(block)
            if size > max_bytes:
                raise SystemExit(f"snapshot input exceeds {max_bytes} bytes: {path}")
            value.update(block)
    return value.hexdigest(), size


def command_bytes(command: list[str]) -> bytes:
    process = subprocess.Popen(command, stdout=subprocess.PIPE)
    assert process.stdout is not None
    output = bytearray()
    with process.stdout:
        for block in iter(lambda: process.stdout.read(1024 * 1024), b""):
            output.extend(block)
            if len(output) > MAX_COMMAND_BYTES:
                process.kill()
                process.wait()
                raise SystemExit(f"command output exceeds {MAX_COMMAND_BYTES} bytes")
    if process.wait() != 0:
        raise SystemExit(f"command failed: {command[0]}")
    return bytes(output)


def source_identity(root: Path) -> dict[str, object]:
    names = command_bytes(
        [
            "git",
            "-C",
            str(root),
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
            *RESULT_EXCLUSIONS,
        ],
    )
    revision = command_bytes(["git", "-C", str(root), "rev-parse", "HEAD"])
    revision_text = revision.decode().strip()
    files = {}
    guards = {}
    raw_names = sorted(name for name in names.split(b"\0") if name)
    if len(raw_names) > MAX_FILES:
        raise SystemExit(f"source file count exceeds {MAX_FILES}")
    total_bytes = 0
    for raw_name in raw_names:
        relative = raw_name.decode("utf-8", "surrogateescape")
        path = root / relative
        if path.is_symlink():
            data = os.readlink(path).encode("utf-8", "surrogateescape")
            sha256 = digest(data)
            size = len(data)
            mode = "symlink"
        elif path.is_file():
            sha256, size = file_digest(path, MAX_SOURCE_FILE_BYTES)
            mode = "executable" if os.access(path, os.X_OK) else "data"
        else:
            sha256 = digest(b"")
            size = 0
            mode = "missing"
        total_bytes += size
        if total_bytes > MAX_SOURCE_TOTAL_BYTES:
            raise SystemExit(f"source bytes exceed {MAX_SOURCE_TOTAL_BYTES}")
        files[relative] = {"sha256": sha256, "mode": mode}
        guards[relative] = guard(path) if path.exists() or path.is_symlink() else {"missing": 1}
    files_sha256 = digest(
        json.dumps(files, ensure_ascii=True, separators=(",", ":"), sort_keys=True).encode()
    )
    guards_sha256 = digest(
        json.dumps(guards, ensure_ascii=True, separators=(",", ":"), sort_keys=True).encode()
    )
    document = {
        "revision": revision_text,
        "files_sha256": files_sha256,
        "guards_sha256": guards_sha256,
        "file_count": len(files),
    }
    return {
        "revision": revision_text,
        "dirty": dirty(root),
        "content_identity": {"complete": True, **document},
        "identity_sha256": digest(
            json.dumps(document, ensure_ascii=True, separators=(",", ":"), sort_keys=True).encode()
        ),
    }


def dirty(root: Path) -> bool:
    result = subprocess.run(
        [
            "git",
            "-C",
            str(root),
            "diff",
            "--quiet",
            "HEAD",
            "--",
            ".",
            *RESULT_EXCLUSIONS,
        ]
    )
    if result.returncode not in (0, 1):
        raise SystemExit("cannot determine source dirty state")
    tracked = command_bytes(
        [
            "git",
            "-C",
            str(root),
            "ls-files",
            "--others",
            "--exclude-standard",
            "-z",
            "--",
            ".",
            *RESULT_EXCLUSIONS,
        ]
    )
    return result.returncode == 1 or bool(tracked)


def remove_tree(path: Path) -> None:
    if not path.exists():
        return
    for directory in (path, *(item for item in path.rglob("*") if item.is_dir())):
        directory.chmod(0o700)
    shutil.rmtree(path)


def copy_private(source: Path, target: Path) -> tuple[dict[str, str], dict[str, int], int]:
    if source.is_symlink() or not source.is_file():
        raise SystemExit(f"snapshot source must be a regular file: {source}")
    target.parent.mkdir(parents=True, exist_ok=True)
    value = hashlib.sha256()
    size = 0
    with source.open("rb") as source_file, target.open("xb") as target_file:
        for block in iter(lambda: source_file.read(1024 * 1024), b""):
            size += len(block)
            if size > MAX_COPY_FILE_BYTES:
                raise SystemExit(
                    f"snapshot copy input exceeds {MAX_COPY_FILE_BYTES} bytes: {source}"
                )
            value.update(block)
            target_file.write(block)
    target.chmod(0o500 if os.access(source, os.X_OK) else 0o400)
    mode = "executable" if os.access(source, os.X_OK) else "data"
    return {"sha256": value.hexdigest(), "mode": mode}, guard(target), size


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--source-root", type=Path, required=True)
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--nojournal", type=Path, required=True)
    parser.add_argument("--output-parent", type=Path, required=True)
    parser.add_argument("--legacy-v2-results", type=Path)
    parser.add_argument("--runner", choices=("run-all.sh", "run-all-v3.sh"), default="run-all.sh")
    args = parser.parse_args()
    source_root = args.source_root.resolve()
    source_bench = source_root / "benchmarks/runtime-tracing"
    runner = source_bench / args.runner
    if runner.is_symlink() or not runner.is_file() or not os.access(runner, os.X_OK):
        raise SystemExit(f"snapshot runner must be an executable regular file: {runner}")
    runner_relative = str(runner.relative_to(source_root))
    if args.runner == "run-all-v3.sh" and args.legacy_v2_results is None:
        raise SystemExit("v3 snapshot requires --legacy-v2-results")
    legacy_source = args.legacy_v2_results.resolve() if args.legacy_v2_results else None
    if legacy_source is not None and (legacy_source.is_symlink() or not legacy_source.is_file()):
        raise SystemExit(f"legacy v2 evidence must be a regular file: {legacy_source}")
    output_parent = args.output_parent.resolve()
    staging = output_parent / f".staging-{os.getpid()}"
    staging_root = staging / "sema"
    final = None
    files = {}
    guards = {}
    copied_bytes = 0
    try:
        frozen_source = source_identity(source_root)
        legacy_source_guard = guard(legacy_source) if legacy_source else None
        for source in sorted(source_bench.rglob("*")):
            relative = source.relative_to(source_root)
            if any(part in EXCLUDED_PARTS for part in relative.parts):
                continue
            if source.is_dir():
                continue
            if len(files) >= MAX_FILES:
                raise SystemExit(f"snapshot file count exceeds {MAX_FILES}")
            identity, file_guard, size = copy_private(source, staging_root / relative)
            files[str(relative)] = identity
            guards[str(relative)] = file_guard
            copied_bytes += size
            if copied_bytes > MAX_COPY_TOTAL_BYTES:
                raise SystemExit(f"snapshot bytes exceed {MAX_COPY_TOTAL_BYTES}")
        baseline_sha, _ = file_digest(args.baseline.resolve(), MAX_COPY_FILE_BYTES)
        nojournal_sha, _ = file_digest(args.nojournal.resolve(), MAX_COPY_FILE_BYTES)
        if baseline_sha == nojournal_sha:
            raise SystemExit("baseline and no-journal binaries must differ")
        binary_relatives = {
            "baseline": f"bin/sema-{baseline_sha}",
            "nojournal": f"bin/sema-{nojournal_sha}",
        }
        binaries = {}
        binary_guards = {}
        for name, source in (
            ("baseline", args.baseline.resolve()),
            ("nojournal", args.nojournal.resolve()),
        ):
            identity, binary_guards[name], size = copy_private(
                source, staging_root / binary_relatives[name]
            )
            expected_sha = baseline_sha if name == "baseline" else nojournal_sha
            if identity["sha256"] != expected_sha:
                raise SystemExit(f"snapshot {name} binary changed while copying")
            copied_bytes += size
            if copied_bytes > MAX_COPY_TOTAL_BYTES:
                raise SystemExit(f"snapshot bytes exceed {MAX_COPY_TOTAL_BYTES}")
            binaries[name] = {**identity, "relative_path": binary_relatives[name]}
        evidence = {}
        evidence_guards = {}
        if legacy_source is not None:
            legacy_sha, _ = file_digest(legacy_source, MAX_COPY_FILE_BYTES)
            relative = f"evidence/legacy-v2-{legacy_sha}.json"
            identity_value, evidence_guards["legacy_v2"], size = copy_private(
                legacy_source, staging_root / relative
            )
            if (
                identity_value["sha256"] != legacy_sha
                or guard(legacy_source) != legacy_source_guard
            ):
                raise SystemExit("legacy v2 evidence changed while copying")
            copied_bytes += size
            if copied_bytes > MAX_COPY_TOTAL_BYTES:
                raise SystemExit(f"snapshot bytes exceed {MAX_COPY_TOTAL_BYTES}")
            evidence["legacy_v2"] = {
                **identity_value,
                "relative_path": relative,
            }
        document = {
            "schema": SCHEMA,
            "runner": runner_relative,
            "files": files,
            "binaries": binaries,
            "evidence": evidence,
        }
        identity = digest(
            json.dumps(document, ensure_ascii=True, separators=(",", ":"), sort_keys=True).encode()
        )
        if source_identity(source_root) != frozen_source:
            raise SystemExit("source changed while creating execution snapshot")
        final = output_parent / f"snapshot-{identity}"
        if final.exists():
            raise SystemExit(f"snapshot destination already exists: {final}")
        staging.rename(final)
        final_root = final / "sema"
        manifest = {
            **document,
            "identity_sha256": identity,
            "harness_root": str(final_root),
            "source_root": str(source_root),
            "source": frozen_source,
            "guards": {
                "files": guards,
                "binaries": binary_guards,
                "evidence": evidence_guards,
            },
            "binary_paths": {
                name: str(final_root / relative) for name, relative in binary_relatives.items()
            },
            "evidence_paths": {
                name: str(final_root / entry["relative_path"]) for name, entry in evidence.items()
            },
        }
        manifest_path = final_root / "snapshot.json"
        manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
        manifest_path.chmod(0o400)
        owner_path = final_root / "snapshot.owner"
        owner_path.write_text(str(output_parent) + "\n")
        owner_path.chmod(0o400)
        for directory in sorted(
            (path for path in final_root.rglob("*") if path.is_dir()), reverse=True
        ):
            directory.chmod(0o500)
        final_root.chmod(0o500)
        final.chmod(0o500)
        print(
            "\t".join(
                (
                    str(final_root),
                    manifest["binary_paths"]["baseline"],
                    manifest["binary_paths"]["nojournal"],
                    manifest["evidence_paths"].get("legacy_v2", ""),
                )
            )
        )
    except BaseException:
        if final is not None and final.exists():
            remove_tree(final)
        if staging.exists():
            remove_tree(staging)
        raise


if __name__ == "__main__":
    main()
