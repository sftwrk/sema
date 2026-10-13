#!/usr/bin/env python3
"""Qualified or diagnostic evidence harness for domain_ops.construct_modular."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path
from typing import Any

HERE = Path(__file__).resolve().parent
SEMA_ROOT = HERE.parents[1]
sys.path.insert(0, str(HERE.parent / "runtime-tracing"))

import lanelib  # noqa: E402

OPERATION_ID = "domain_ops.construct_modular"
SHARD_SCHEMA = "sema.scientific-benchmark-evidence-shard/v1"
FINAL_SCHEMA = "sema.scientific-benchmark-matrix/v1"
QUALIFYING_REPORT_SCHEMA = "sema.scientific-qualifying-report/v1"
DIAGNOSTIC_REPORT_SCHEMA = "sema.scientific-diagnostic-report/v1"
PROTOCOL_PATH = HERE / "protocol.json"
MANIFEST_PATH = HERE / "qualifying-manifest.json"
WORKLOAD = HERE / "workload"
REJECTIONS = HERE / "rejections"
RESULTS_PREFIX = "benchmarks/scientific-modular/results/"
MAX_IDENTITY_BYTES = 64 * 1024 * 1024
ARMS = ("tree_off", "vm_off", "tree_standard", "vm_standard")
SHARD_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "source_sha256",
    "tree_sha256",
    "commit_sha",
    "protocol_sha256",
    "test_sha256",
    "manifest_sha256",
    "report_sha256",
    "platform",
}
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
PLATFORM_FIELDS = {
    "platform",
    "runner",
    "target_triple",
    "binary_format",
    "binary_sha256",
    "result",
}
REPORT_FIELDS = {
    "schema",
    "operation_id",
    "result",
    "qualifying",
    "manifest_sha256",
    "manifest",
    "protocol_sha256",
    "protocol",
    "identity",
    "machine",
    "toolchain",
    "measurements",
    "phase_results",
    "failures",
}
SOURCE_FILES = (
    "benchmarks/scientific-modular/benchmark.py",
    "benchmarks/scientific-modular/protocol.json",
    "benchmarks/scientific-modular/qualifying-manifest.json",
    "benchmarks/scientific-modular/workload/sema.toml",
    "benchmarks/scientific-modular/workload/src/main.sema",
    "benchmarks/scientific-modular/rejections/tensor/sema.toml",
    "benchmarks/scientific-modular/rejections/tensor/src/main.sema",
    "benchmarks/scientific-modular/rejections/tensor-rank2/sema.toml",
    "benchmarks/scientific-modular/rejections/tensor-rank2/src/main.sema",
    "benchmarks/scientific-modular/rejections/bridge/sema.toml",
    "benchmarks/scientific-modular/rejections/bridge/src/main.sema",
    "benchmarks/scientific-modular/rejections/bridge/foreign/echo.py",
    "benchmarks/runtime-tracing/lanelib.py",
    "crates/sema-runtime/src/domains.rs",
    "crates/sema-runtime/src/json.rs",
    "crates/sema-runtime/src/native_registry.rs",
    "crates/sema-runtime/src/prelude.rs",
)
TEST_FILES = (
    "benchmarks/scientific-modular/test_benchmark.py",
    "crates/sema-runtime/tests/scientific_domains.rs",
)


class EvidenceError(RuntimeError):
    pass


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--sema", type=Path, required=True)
    parser.add_argument("--rustc", default=os.environ.get("RUSTC", "rustc"))
    parser.add_argument("--cargo", default=os.environ.get("CARGO", "cargo"))
    parser.add_argument("--warmups", type=int)
    parser.add_argument("--samples", type=int)
    parser.add_argument("--json-out", type=Path)
    parser.add_argument("--report-out", type=Path)
    return parser.parse_args()


def command_bytes(command: list[str]) -> bytes:
    completed = subprocess.run(command, capture_output=True, timeout=30)
    if completed.returncode != 0:
        detail = (completed.stderr or completed.stdout).decode("utf-8", "replace")
        raise EvidenceError(f"command failed: {' '.join(command)}: {detail.strip()}")
    return completed.stdout


def lower_sha(value: Any, lengths: set[int] = {64}) -> bool:
    return (
        isinstance(value, str)
        and len(value) in lengths
        and all(character in "0123456789abcdef" for character in value)
    )


def canonical_bytes(value: Any) -> bytes:
    return (json.dumps(value, indent=2, sort_keys=True) + "\n").encode()


def raw_sha256(value: bytes) -> str:
    return hashlib.sha256(value).hexdigest()


def files_digest(relative_paths: tuple[str, ...]) -> str:
    entries = {}
    for relative in relative_paths:
        path = SEMA_ROOT / relative
        if not path.is_file():
            raise EvidenceError(f"identity input is missing: {relative}")
        entries[relative] = lanelib.digest_file(path)
    return lanelib.digest_json(entries)


def ensure_source_tree_has_no_runtime_artifacts() -> None:
    generated = sorted(path for path in HERE.rglob(".sema") if path.is_dir())
    if generated:
        raise EvidenceError(f"generated source-tree runtime artifacts exist: {generated}")


def tree_identity() -> dict[str, Any]:
    ensure_source_tree_has_no_runtime_artifacts()
    commit_sha = command_bytes(["git", "-C", str(SEMA_ROOT), "rev-parse", "HEAD"]).decode().strip()
    diff = command_bytes(
        [
            "git",
            "-C",
            str(SEMA_ROOT),
            "diff",
            "--binary",
            "HEAD",
            "--",
            ".",
            ":(exclude)benchmarks/scientific-modular/results/**",
        ]
    )
    names = command_bytes(
        ["git", "-C", str(SEMA_ROOT), "ls-files", "--others", "--exclude-standard", "-z"]
    )
    if len(diff) > MAX_IDENTITY_BYTES:
        raise EvidenceError("tracked diff exceeds identity byte bound")
    untracked = hashlib.sha256()
    count = 0
    total_bytes = 0
    for raw_name in sorted(name for name in names.split(b"\0") if name):
        relative = raw_name.decode("utf-8", "surrogateescape")
        if relative.startswith(RESULTS_PREFIX):
            continue
        path = (SEMA_ROOT / relative).resolve()
        if not path.is_relative_to(SEMA_ROOT.resolve()) or not path.is_file():
            raise EvidenceError(f"untracked identity input escapes or is not a file: {relative}")
        data = path.read_bytes()
        total_bytes += len(data)
        if total_bytes > MAX_IDENTITY_BYTES:
            raise EvidenceError("untracked inputs exceed identity byte bound")
        untracked.update(raw_name)
        untracked.update(b"\0")
        untracked.update(data)
        untracked.update(b"\0")
        count += 1
    document = {
        "commit_sha": commit_sha,
        "tracked_diff_sha256": raw_sha256(diff),
        "tracked_diff_bytes": len(diff),
        "untracked_sha256": untracked.hexdigest(),
        "untracked_files": count,
        "untracked_bytes": total_bytes,
        "results_prefix_excluded": RESULTS_PREFIX,
    }
    return {**document, "tree_sha256": lanelib.digest_json(document)}


def load_configuration(
    warmups_override: int | None, samples_override: int | None
) -> tuple[dict[str, Any], dict[str, Any], bool]:
    protocol_raw = PROTOCOL_PATH.read_bytes()
    protocol = json.loads(protocol_raw)
    manifest = json.loads(MANIFEST_PATH.read_text(encoding="utf-8"))
    if manifest["protocol_sha256"] != raw_sha256(protocol_raw):
        raise EvidenceError("qualifying manifest protocol digest is stale")
    if protocol["operation_id"] != OPERATION_ID or manifest["operation_id"] != OPERATION_ID:
        raise EvidenceError("operation binding is stale")
    for field in ("phases", "budgets"):
        if protocol[field] != manifest[field]:
            raise EvidenceError(f"qualifying {field} differ from the checked-in protocol")
    if protocol["warmups"] != manifest["qualifying"]["warmups"]:
        raise EvidenceError("qualifying warmups differ from the checked-in protocol")
    if protocol["samples"] != manifest["qualifying"]["samples"]:
        raise EvidenceError("qualifying samples differ from the checked-in protocol")
    if protocol["required_platforms"] != list(manifest["platforms"]):
        raise EvidenceError("qualifying platform order differs from the manifest")
    diagnostic = warmups_override is not None or samples_override is not None
    if warmups_override is not None:
        protocol["warmups"] = warmups_override
    if samples_override is not None:
        protocol["samples"] = samples_override
    if not 0 <= protocol["warmups"] <= 5 or not 3 <= protocol["samples"] <= 30:
        raise EvidenceError("warmups must be 0..5 and samples must be 3..30")
    return protocol, manifest, not diagnostic


def native_binary_format(binary: Path, target: str) -> str:
    header = binary.read_bytes()
    magic = header[:4]
    if target == "aarch64-apple-darwin" and magic in (b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf"):
        byteorder = "little" if magic == b"\xcf\xfa\xed\xfe" else "big"
        if int.from_bytes(header[4:8], byteorder) == 0x0100000C:
            return "mach-o-arm64"
    if target == "x86_64-unknown-linux-gnu" and magic == b"\x7fELF" and len(header) >= 20:
        byteorder = "little" if header[5] == 1 else "big"
        if header[4] == 2 and int.from_bytes(header[18:20], byteorder) == 62:
            return "elf-x86_64"
    if target == "x86_64-pc-windows-msvc" and magic[:2] == b"MZ" and len(header) >= 64:
        offset = int.from_bytes(header[60:64], "little")
        if header[offset : offset + 4] == b"PE\0\0" and int.from_bytes(header[offset + 4 : offset + 6], "little") == 0x8664:
            return "pe-x86_64"
    raise EvidenceError(f"binary format does not match target {target}")


def platform_id() -> str:
    machine = platform.machine().lower()
    if sys.platform == "darwin" and machine == "arm64":
        return "macos-arm64"
    if sys.platform.startswith("linux") and machine in ("x86_64", "amd64"):
        return "linux-x86_64"
    if sys.platform == "win32" and machine in ("x86_64", "amd64"):
        return "windows-x86_64"
    raise EvidenceError(f"unsupported native platform: {sys.platform}/{machine}")


def platform_record(binary: Path, rustc: str, manifest: dict[str, Any]) -> dict[str, str]:
    rustc_text = lanelib.command_output([rustc, "--version", "--verbose"])
    target = next(
        (line.removeprefix("host: ") for line in rustc_text.splitlines() if line.startswith("host: ")),
        "",
    )
    identifier = platform_id()
    expected = manifest["platforms"][identifier]
    actual_format = native_binary_format(binary, target)
    if target != expected["target_triple"] or actual_format != expected["binary_format"]:
        raise EvidenceError(f"native platform mapping mismatch for {identifier}")
    return {
        "platform": identifier,
        "runner": expected["runner"],
        "target_triple": target,
        "binary_format": actual_format,
        "binary_sha256": lanelib.digest_file(binary),
        "result": "PASS",
    }


def protocol_sha256(protocol: dict[str, Any], qualifying: bool) -> str:
    return lanelib.digest_file(PROTOCOL_PATH) if qualifying else lanelib.digest_json(protocol)


def identity_bundle(
    binary: Path, rustc: str, protocol: dict[str, Any], manifest: dict[str, Any], qualifying: bool
) -> dict[str, Any]:
    tree = tree_identity()
    return {
        "source_sha256": files_digest(SOURCE_FILES),
        "tree_sha256": tree["tree_sha256"],
        "commit_sha": tree["commit_sha"],
        "protocol_sha256": protocol_sha256(protocol, qualifying),
        "test_sha256": files_digest(TEST_FILES),
        "manifest_sha256": lanelib.digest_file(MANIFEST_PATH),
        "platform": platform_record(binary, rustc, manifest),
        "tree": tree,
    }


def expected_tagged_values(manifest: dict[str, Any]) -> list[dict[str, Any]]:
    return [
        {
            "$sema.codec": 1,
            "$sema.type": "modint",
            "$sema.value": {"value": value, "modulus": modulus},
        }
        for value, modulus in manifest["tagged_values"]
    ]


def parse_tagged_stdout(stdout: str, manifest: dict[str, Any]) -> str:
    if not stdout.endswith("\n") or stdout.count("\n") != 1:
        raise EvidenceError("workload stdout must contain exactly one newline-terminated JSON value")
    try:
        actual = json.loads(stdout[:-1])
    except json.JSONDecodeError as error:
        raise EvidenceError(f"workload stdout is not JSON: {error}") from error
    expected = expected_tagged_values(manifest)
    if actual != expected:
        raise EvidenceError(f"tagged modular output mismatch: {actual!r}")
    return lanelib.digest_json(actual)


def artifact_semantic(artifact: dict[str, Any]) -> dict[str, Any]:
    return {
        "events": artifact["events"],
        "kind_sequence_sha256": artifact["kind_sequence_sha256"],
        "kind_counts": artifact["kind_counts"],
        "effect_op_counts": artifact["effect_op_counts"],
    }


def validate_artifact(artifact: dict[str, Any], level: str, manifest: dict[str, Any]) -> str:
    expected = manifest["artifacts"][level]
    if level == "off":
        if artifact != expected:
            raise EvidenceError(f"journal-off artifact is not exactly empty: {artifact}")
    else:
        if artifact["bytes"] <= 0 or artifact_semantic(artifact) != expected:
            raise EvidenceError(f"standard artifact contract mismatch: {artifact}")
    return lanelib.digest_json(artifact_semantic(artifact))


def parse_structured_error(output: str) -> dict[str, str]:
    if any(token in output.lower() for token in ("panicked at", "stack backtrace", "panic:")):
        raise EvidenceError("rejection path panicked")
    prefix = "[sema] uncaught error — self-repair packet:"
    if prefix not in output or "## Error\n\n**" not in output:
        raise EvidenceError("rejection did not reach the runtime self-repair stage")
    tail = output.split("## Error\n\n**", 1)[1]
    kind, rest = tail.split("** — ", 1)
    message = rest.split(" [main.sema:", 1)[0].strip()
    return {"kind": kind, "stage": "runtime-self-repair", "message": message}


def rejection_matches(record: dict[str, Any], expected: dict[str, str]) -> bool:
    """Match the typed boundary; retain diagnostic wording only as evidence."""
    return (
        set(expected) == {"kind", "stage"}
        and record.get("kind") == expected["kind"]
        and record.get("stage") == expected["stage"]
    )


def validate_platform(value: Any, manifest: dict[str, Any]) -> list[str]:
    if not isinstance(value, dict) or set(value) != PLATFORM_FIELDS:
        return [f"platform fields must be exactly {sorted(PLATFORM_FIELDS)}"]
    errors = []
    mapping = manifest["platforms"].get(value["platform"])
    if not mapping:
        errors.append("unknown platform")
    elif any(value[field] != mapping[field] for field in ("runner", "target_triple", "binary_format")):
        errors.append("platform runner/triple/format mapping mismatch")
    if value["result"] != "PASS":
        errors.append("platform result must be PASS")
    if not lower_sha(value["binary_sha256"]):
        errors.append("binary_sha256 must be a lowercase SHA-256")
    return errors


def validate_measurements(report: dict[str, Any], manifest: dict[str, Any]) -> list[str]:
    errors = []
    protocol = json.loads(PROTOCOL_PATH.read_text(encoding="utf-8"))
    if report["protocol"] != protocol or report["protocol_sha256"] != manifest["protocol_sha256"]:
        errors.append("report protocol is not the immutable qualifying protocol")
    measurements = report["measurements"]
    fields = {
        "check",
        "first_run",
        "warm",
        "trace_overhead",
        "tagged_output_sha256",
        "artifact_runs",
        "rejections",
    }
    if not isinstance(measurements, dict) or set(measurements) != fields:
        return errors + [f"measurement fields must be exactly {sorted(fields)}"]
    samples = protocol["samples"]
    runs = 1 + protocol["warmups"] + samples
    if len(measurements["check"].get("samples_ms", [])) != samples:
        errors.append("check sample count mismatch")
    if set(measurements["first_run"]) != set(ARMS) or set(measurements["warm"]) != set(ARMS):
        errors.append("runtime arm set mismatch")
    if set(measurements["trace_overhead"]) != {"tree", "vm"}:
        errors.append("trace overhead arm set mismatch")
    if not lower_sha(measurements["tagged_output_sha256"]):
        errors.append("tagged output digest is invalid")
    if set(measurements["artifact_runs"]) != set(ARMS):
        errors.append("artifact arm set mismatch")
    else:
        for arm, records in measurements["artifact_runs"].items():
            if len(records) != runs:
                errors.append(f"{arm} artifact run count mismatch")
                continue
            level = "standard" if arm.endswith("standard") else "off"
            for record in records:
                if set(record) != {"run", "artifact", "semantic_sha256"}:
                    errors.append(f"{arm} artifact record fields mismatch")
                    break
                try:
                    actual = validate_artifact(record["artifact"], level, manifest)
                except EvidenceError as error:
                    errors.append(str(error))
                    break
                if record["semantic_sha256"] != actual:
                    errors.append(f"{arm} artifact semantic digest mismatch")
                    break
    if set(measurements["rejections"]) != set(manifest["rejections"]):
        errors.append("rejection phase set mismatch")
    else:
        for name, engines in measurements["rejections"].items():
            if set(engines) != {"tree", "vm"}:
                errors.append(f"{name} rejection engine set mismatch")
                continue
            for record in engines.values():
                expected = manifest["rejections"][name]
                if not rejection_matches(record, expected):
                    errors.append(f"{name} structured rejection mismatch")
                if record.get("returncode") == 0 or record.get("panic") is not False:
                    errors.append(f"{name} rejection result is unsafe")
                if not lower_sha(record.get("output_sha256")):
                    errors.append(f"{name} rejection digest is invalid")
    return errors


def validate_report(
    report_raw: bytes, shard: dict[str, Any], manifest: dict[str, Any], expected: dict[str, Any]
) -> list[str]:
    errors = []
    if raw_sha256(report_raw) != shard.get("report_sha256"):
        errors.append("report digest mismatch")
    try:
        report = json.loads(report_raw)
    except json.JSONDecodeError:
        return errors + ["report is not JSON"]
    if not isinstance(report, dict) or set(report) != REPORT_FIELDS:
        return errors + [f"report fields must be exactly {sorted(REPORT_FIELDS)}"]
    if report["schema"] != QUALIFYING_REPORT_SCHEMA or not report["qualifying"]:
        errors.append("report is not qualifying")
    if report["result"] != "PASS" or report["failures"]:
        errors.append("report must be a failure-free PASS")
    if report["manifest"] != manifest or report["manifest_sha256"] != shard["manifest_sha256"]:
        errors.append("report manifest mismatch")
    phases = report["phase_results"]
    if not isinstance(phases, dict) or set(phases) != set(manifest["phases"]):
        errors.append("report phase set mismatch")
    elif any(result != "PASS" for result in phases.values()):
        errors.append("every report phase must PASS")
    errors.extend(validate_measurements(report, manifest))
    for field in (
        "source_sha256",
        "tree_sha256",
        "commit_sha",
        "protocol_sha256",
        "test_sha256",
        "manifest_sha256",
    ):
        if report["identity"].get(field) != expected[field] or shard.get(field) != expected[field]:
            errors.append(f"stale {field}")
    platform_id = shard["platform"]["platform"]
    expected_platform = expected.get("platforms", {}).get(platform_id, expected.get("platform"))
    if report["identity"].get("platform") != expected_platform or shard["platform"] != expected_platform:
        errors.append("stale platform")
    return errors


def validate_shard(
    shard: Any, report_raw: bytes, manifest: dict[str, Any], expected: dict[str, Any]
) -> list[str]:
    if not isinstance(shard, dict) or set(shard) != SHARD_FIELDS:
        return [f"shard fields must be exactly {sorted(SHARD_FIELDS)}"]
    errors = []
    if shard["schema"] != SHARD_SCHEMA or shard["operation_id"] != OPERATION_ID:
        errors.append("shard schema or operation is stale")
    if shard["result"] != "PASS":
        errors.append("shard result must be PASS")
    for field in (
        "source_sha256",
        "tree_sha256",
        "protocol_sha256",
        "test_sha256",
        "manifest_sha256",
        "report_sha256",
    ):
        if not lower_sha(shard[field]):
            errors.append(f"{field} must be a lowercase SHA-256")
    if not lower_sha(shard["commit_sha"], {40, 64}):
        errors.append("commit_sha must be a lowercase commit hash")
    errors.extend(validate_platform(shard["platform"], manifest))
    errors.extend(validate_report(report_raw, shard, manifest, expected))
    return errors


def aggregate_shards(
    bundles: list[tuple[dict[str, Any], bytes]], manifest: dict[str, Any], current: dict[str, Any]
) -> dict[str, Any]:
    errors = [
        error
        for shard, report_raw in bundles
        for error in validate_shard(shard, report_raw, manifest, current)
    ]
    if errors:
        raise EvidenceError("; ".join(errors))
    required = list(manifest["platforms"])
    platforms = [shard["platform"]["platform"] for shard, _ in bundles]
    if Counter(platforms) != Counter(required):
        raise EvidenceError(f"shards must contain each required platform exactly once: {required}")
    common = (
        "operation_id",
        "source_sha256",
        "tree_sha256",
        "commit_sha",
        "protocol_sha256",
        "test_sha256",
        "manifest_sha256",
    )
    if len({tuple(shard[field] for field in common) for shard, _ in bundles}) != 1:
        raise EvidenceError("shards are mixed-source")
    first = bundles[0][0]
    document = {
        "schema": FINAL_SCHEMA,
        "operation_id": OPERATION_ID,
        "result": "PASS",
        "source_sha256": first["source_sha256"],
        "tree_sha256": first["tree_sha256"],
        "commit_sha": first["commit_sha"],
        "protocol_sha256": first["protocol_sha256"],
        "test_sha256": first["test_sha256"],
        "platforms": [
            {field: shard["platform"][field] for field in (
                "platform", "runner", "target_triple", "binary_sha256", "result"
            )}
            for shard, _ in sorted(bundles, key=lambda item: item[0]["platform"]["platform"])
        ],
    }
    if set(document) != FINAL_FIELDS:
        raise EvidenceError("aggregated v1 fields drifted")
    return document


def run_success(
    binary: Path,
    project: Path,
    environment: dict[str, str],
    timeout: int,
    level: str,
    manifest: dict[str, Any],
):
    before = lanelib.run_dirs(project)
    measured = lanelib.run_measured(
        [str(binary), "run", str(project)], environment, timeout_s=timeout
    )
    artifact = lanelib.artifact_identity(lanelib.new_run_dir(project, before))
    output_sha = parse_tagged_stdout(measured.stdout, manifest)
    artifact_sha = validate_artifact(artifact, level, manifest)
    return measured, artifact, output_sha, artifact_sha


def measured_record(measured: lanelib.ReapedProcess) -> dict[str, Any]:
    return {
        "wall_ms": measured.elapsed_ms,
        "cpu_ms": measured.utime_ms + measured.stime_ms,
        "peak_rss_bytes": measured.max_rss_bytes,
        "minor_faults": measured.minor_faults,
        "major_faults": measured.major_faults,
    }


def distribution(values: list[float]) -> dict[str, Any]:
    result = lanelib.distribution(values)
    median = result["median_ms"]
    result.update(
        {
            "mean_ms": statistics.fmean(values),
            "population_stdev_ms": statistics.pstdev(values),
            "median_absolute_deviation_ms": statistics.median(abs(value - median) for value in values),
        }
    )
    return result


def prepare_rejection(root: Path, name: str) -> Path:
    destination = root / f"reject-{name}"
    shutil.copytree(REJECTIONS / name, destination)
    return destination


def run_rejections(
    binary: Path, root: Path, environment: dict[str, str], timeout: int, manifest: dict[str, Any]
) -> dict[str, Any]:
    records = {}
    for name, expected in manifest["rejections"].items():
        project = prepare_rejection(root, name)
        records[name] = {}
        for engine in ("tree", "vm"):
            arm_environment = environment.copy()
            if engine == "vm":
                arm_environment["SEMA_VM"] = "1"
            measured = lanelib.run_measured(
                [str(binary), "run", str(project)],
                arm_environment,
                timeout_s=timeout,
                check=False,
            )
            output = measured.stdout + measured.stderr
            actual = parse_structured_error(output)
            if measured.returncode == 0 or not rejection_matches(actual, expected):
                raise EvidenceError(f"{name}/{engine} rejection mismatch: {actual}")
            records[name][engine] = {
                **actual,
                "returncode": measured.returncode,
                "output_sha256": lanelib.digest_text(output),
                "panic": False,
            }
    return records


def run_benchmark(
    binary: Path, protocol: dict[str, Any], manifest: dict[str, Any]
) -> tuple[dict[str, Any], dict[str, str], list[str]]:
    timeout = protocol["timeout_seconds"]
    environment = lanelib.controlled_environment()
    levels = {arm: "standard" if arm.endswith("standard") else "off" for arm in ARMS}
    with tempfile.TemporaryDirectory(prefix="sema-scientific-modular-") as temporary:
        root = Path(temporary)
        projects = {
            arm: lanelib.prepare_project(root, WORKLOAD, arm, levels[arm]) for arm in ARMS
        }
        environments = {}
        for arm in ARMS:
            environments[arm] = environment.copy()
            if arm.startswith("vm"):
                environments[arm]["SEMA_VM"] = "1"

        check_times = []
        for _ in range(protocol["samples"]):
            measured = lanelib.run_measured(
                [str(binary), "check", str(projects["tree_off"])],
                environment,
                timeout_s=timeout,
            )
            check_times.append(measured.elapsed_ms)

        first_run = {}
        samples = {arm: lanelib.SampleSet() for arm in ARMS}
        artifact_runs = {arm: [] for arm in ARMS}
        output_digests = set()
        for arm in ARMS:
            measured, artifact, output_sha, artifact_sha = run_success(
                binary, projects[arm], environments[arm], timeout, levels[arm], manifest
            )
            first_run[arm] = measured_record(measured)
            artifact_runs[arm].append(
                {"run": "first", "artifact": artifact, "semantic_sha256": artifact_sha}
            )
            output_digests.add(output_sha)

        for index in range(protocol["warmups"]):
            for arm in ARMS[index % len(ARMS) :] + ARMS[: index % len(ARMS)]:
                _, artifact, output_sha, artifact_sha = run_success(
                    binary, projects[arm], environments[arm], timeout, levels[arm], manifest
                )
                artifact_runs[arm].append(
                    {"run": f"warmup-{index}", "artifact": artifact, "semantic_sha256": artifact_sha}
                )
                output_digests.add(output_sha)

        for index in range(protocol["samples"]):
            for arm in ARMS[index % len(ARMS) :] + ARMS[: index % len(ARMS)]:
                measured, artifact, output_sha, artifact_sha = run_success(
                    binary, projects[arm], environments[arm], timeout, levels[arm], manifest
                )
                samples[arm].add(measured)
                artifact_runs[arm].append(
                    {"run": f"sample-{index}", "artifact": artifact, "semantic_sha256": artifact_sha}
                )
                output_digests.add(output_sha)

        rejections = run_rejections(binary, root, environment, timeout, manifest)

    summaries = {arm: values.summary() for arm, values in samples.items()}
    for summary in summaries.values():
        summary["wall"] = distribution(summary["wall"]["samples_ms"])
        summary["cpu"] = distribution(summary["cpu"]["samples_ms"])
    overhead = {
        "tree": lanelib.overhead(summaries["tree_off"], summaries["tree_standard"]),
        "vm": lanelib.overhead(summaries["vm_off"], summaries["vm_standard"]),
    }
    failures = []
    budgets = manifest["budgets"]
    check = distribution(check_times)
    if check["p95_ms"] > budgets["check_p95_ms"]:
        failures.append("check p95 budget exceeded")
    for arm in ARMS:
        if first_run[arm]["wall_ms"] > budgets["first_run_wall_ms"]:
            failures.append(f"{arm} first-run budget exceeded")
        if summaries[arm]["wall"]["p95_ms"] > budgets["warm_p95_ms"]:
            failures.append(f"{arm} warm p95 budget exceeded")
        if summaries[arm]["peak_rss"]["p95_bytes"] > budgets["peak_rss_bytes"]:
            failures.append(f"{arm} peak RSS budget exceeded")
    for engine in ("tree", "vm"):
        if overhead[engine]["median_overhead_pct"] > budgets["trace_median_overhead_pct"]:
            failures.append(f"{engine} trace median overhead budget exceeded")
    if len(output_digests) != 1:
        failures.append("tagged output identity differs across executions")
    phase_results = {phase: "PASS" for phase in manifest["phases"]}
    if failures:
        phase_results = {phase: "FAIL" for phase in manifest["phases"]}
    return (
        {
            "check": check,
            "first_run": first_run,
            "warm": summaries,
            "trace_overhead": overhead,
            "tagged_output_sha256": next(iter(output_digests)) if len(output_digests) == 1 else None,
            "artifact_runs": artifact_runs,
            "rejections": rejections,
        },
        phase_results,
        failures,
    )


def atomic_write(path: Path, raw: bytes) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    temporary.write_bytes(raw)
    os.replace(temporary, path)


def tombstone(path: Path | None) -> None:
    if not path or not path.exists():
        return
    stale = path.with_name(f"{path.name}.stale")
    if stale.exists():
        stale.unlink()
    os.replace(path, stale)


def require_scientific_binary(path: Path) -> Path:
    """Preflight the binary; this harness supplies its own immutable evidence."""
    binary = path.expanduser().resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        raise EvidenceError(f"Sema binary is not executable: {binary}")
    return binary


def main() -> int:
    args = parse_args()
    tombstone(args.json_out)
    if args.report_out != args.json_out:
        tombstone(args.report_out)
    binary = require_scientific_binary(args.sema)
    protocol, manifest, qualifying = load_configuration(args.warmups, args.samples)
    initial_identity = identity_bundle(binary, args.rustc, protocol, manifest, qualifying)
    measurements, phase_results, failures = run_benchmark(binary, protocol, manifest)
    final_identity = identity_bundle(binary, args.rustc, protocol, manifest, qualifying)
    if initial_identity != final_identity:
        raise EvidenceError("source, test, protocol, manifest, tree, or binary identity changed")
    result = "PASS" if qualifying and not failures else "DIAGNOSTIC_PASS" if not failures else "FAIL"
    report = {
        "schema": QUALIFYING_REPORT_SCHEMA if qualifying else DIAGNOSTIC_REPORT_SCHEMA,
        "operation_id": OPERATION_ID,
        "result": result,
        "qualifying": qualifying,
        "manifest_sha256": initial_identity["manifest_sha256"],
        "manifest": manifest,
        "protocol_sha256": initial_identity["protocol_sha256"],
        "protocol": protocol,
        "identity": initial_identity,
        "machine": lanelib.machine_identity(),
        "toolchain": lanelib.toolchain_identity(binary, args.rustc, args.cargo),
        "measurements": measurements,
        "phase_results": phase_results,
        "failures": failures,
    }
    report_raw = canonical_bytes(report)
    if args.report_out:
        atomic_write(args.report_out, report_raw)
    if failures:
        raise EvidenceError("; ".join(failures))
    if not qualifying:
        if args.json_out:
            atomic_write(args.json_out, report_raw)
        print(
            f"{OPERATION_ID}: DIAGNOSTIC_PASS samples={protocol['samples']} "
            f"warmups={protocol['warmups']} no_qualifying_shard=true"
        )
        return 0
    shard = {
        "schema": SHARD_SCHEMA,
        "operation_id": OPERATION_ID,
        "result": "PASS",
        "source_sha256": initial_identity["source_sha256"],
        "tree_sha256": initial_identity["tree_sha256"],
        "commit_sha": initial_identity["commit_sha"],
        "protocol_sha256": initial_identity["protocol_sha256"],
        "test_sha256": initial_identity["test_sha256"],
        "manifest_sha256": initial_identity["manifest_sha256"],
        "report_sha256": raw_sha256(report_raw),
        "platform": initial_identity["platform"],
    }
    errors = validate_shard(shard, report_raw, manifest, initial_identity)
    if errors:
        raise EvidenceError("; ".join(errors))
    if args.json_out:
        atomic_write(args.json_out, canonical_bytes(shard))
    print(
        f"{OPERATION_ID}: QUALIFYING_PASS platform={shard['platform']['platform']} "
        f"samples={protocol['samples']} report={shard['report_sha256'][:12]}"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (EvidenceError, lanelib.LaneError) as error:
        print(f"scientific modular benchmark failed: {error}", file=sys.stderr)
        raise SystemExit(1)
