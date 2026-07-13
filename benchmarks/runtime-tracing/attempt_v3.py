#!/usr/bin/env python3
"""Retain and qualify complete v3 runtime benchmark attempts without selection."""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import time


ATTEMPT_SCHEMA = "sema.runtime-tracing-attempt/v3"
QUALIFICATION_SCHEMA = "sema.runtime-tracing-first-qualification/v3"
CONSOLIDATED_SCHEMA = "sema.runtime-tracing-consolidated/v3"
MAX_FILES = 64
MAX_FILE_BYTES = 128 * 1024 * 1024
MAX_TOTAL_BYTES = 512 * 1024 * 1024


class AttemptError(RuntimeError):
    """Attempt evidence is unsafe, malformed, or inconsistent."""


def sha256_file(path: Path) -> tuple[str, int]:
    if path.is_symlink() or not path.is_file():
        raise AttemptError(f"attempt digest input must be a regular file: {path}")
    digest = hashlib.sha256()
    size = 0
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            size += len(block)
            if size > MAX_FILE_BYTES:
                raise AttemptError(f"attempt artifact exceeds {MAX_FILE_BYTES} bytes: {path}")
            digest.update(block)
    return digest.hexdigest(), size


def read_json(path: Path) -> dict[str, object]:
    if path.is_symlink() or not path.is_file():
        raise AttemptError(f"attempt JSON must be a regular file: {path}")
    raw = path.read_bytes()
    if len(raw) > MAX_FILE_BYTES:
        raise AttemptError(f"attempt JSON exceeds {MAX_FILE_BYTES} bytes: {path}")
    try:
        value = json.loads(raw, parse_constant=lambda token: (_ for _ in ()).throw(ValueError(token)))
    except (UnicodeDecodeError, ValueError) as error:
        raise AttemptError(f"invalid attempt JSON: {path}: {error}") from error
    if not isinstance(value, dict):
        raise AttemptError(f"attempt JSON is not an object: {path}")
    return value


def atomic_json(path: Path, value: dict[str, object]) -> None:
    temporary = path.with_name(f".{path.name}.{time.time_ns()}.tmp")
    temporary.write_text(json.dumps(value, indent=2, sort_keys=True) + "\n")
    temporary.replace(path)


def checked_paths(
    attempt_root: Path, attempt_dir: Path, stable_results: Path | None = None
) -> tuple[Path, Path, Path | None]:
    root = attempt_root.resolve()
    directory = attempt_dir.resolve()
    if attempt_root.is_symlink() or attempt_dir.is_symlink() or directory.parent != root:
        raise AttemptError("attempt directory must be one direct non-symlink child of attempt root")
    stable = stable_results.resolve() if stable_results else None
    if stable is not None and (
        stable_results.is_symlink() or stable != root.parent.parent / "results-v3"
    ):
        raise AttemptError("stable results path must be the sibling results-v3 directory")
    return root, directory, stable


def artifact_manifest(attempt_dir: Path) -> dict[str, dict[str, object]]:
    files = []
    for path in attempt_dir.rglob("*"):
        if path.name == "attempt.json":
            continue
        if path.is_symlink():
            raise AttemptError(f"attempt artifact must not be a symlink: {path}")
        if path.is_file():
            files.append(path)
    if len(files) > MAX_FILES:
        raise AttemptError(f"attempt artifact count exceeds {MAX_FILES}")
    manifest = {}
    total = 0
    for path in sorted(files):
        digest, size = sha256_file(path)
        total += size
        if total > MAX_TOTAL_BYTES:
            raise AttemptError(f"attempt artifacts exceed {MAX_TOTAL_BYTES} bytes")
        manifest[str(path.relative_to(attempt_dir))] = {"sha256": digest, "bytes": size}
    return manifest


def classify(results_dir: Path) -> tuple[str, bool, str | None]:
    consolidated_path = results_dir / "consolidated-v3.json"
    preflight_path = results_dir / "host-preflight.json"
    if not consolidated_path.is_file() or not preflight_path.is_file():
        return "ABORTED", False, None
    consolidated = read_json(consolidated_path)
    preflight = read_json(preflight_path)
    if preflight.get("status") != "PASS":
        return "INVALID", False, None
    manifest = consolidated.get("manifest")
    lanes = consolidated.get("lanes")
    complete = (
        consolidated.get("schema") == CONSOLIDATED_SCHEMA
        and isinstance(manifest, dict)
        and manifest.get("missing") == []
        and manifest.get("unexpected") == []
        and manifest.get("issues") == []
        and isinstance(lanes, dict)
        and len(lanes) == 10
        and not consolidated.get("fatal_errors")
    )
    verdict = consolidated.get("v3_verdict")
    if not complete or verdict not in {"PASS", "FAIL"}:
        return "FAIL", False, None
    return verdict, True, verdict


def initialize(args: argparse.Namespace) -> int:
    _, attempt_dir, _ = checked_paths(args.attempt_root, args.attempt_dir)
    if not attempt_dir.is_dir():
        raise AttemptError("attempt directory does not exist")
    manifest_path = attempt_dir / "attempt.json"
    if manifest_path.exists():
        existing = read_json(manifest_path)
        expected = (ATTEMPT_SCHEMA, args.attempt_id, args.cold_start_id, "RUNNING")
        actual = tuple(existing.get(key) for key in ("schema", "attempt_id", "cold_start_id", "status"))
        if actual != expected:
            raise AttemptError("existing attempt manifest does not match this invocation")
        return 0
    policy_sha256, _ = sha256_file(args.policy)
    runner_sha256, _ = sha256_file(args.runner)
    atomic_json(
        manifest_path,
        {
            "schema": ATTEMPT_SCHEMA,
            "attempt_id": args.attempt_id,
            "cold_start_contract": "fresh-top-level-private-snapshot-suite/v1",
            "cold_start_id": args.cold_start_id,
            "started_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "policy_sha256": policy_sha256,
            "runner_sha256": runner_sha256,
            "status": "RUNNING",
        },
    )
    return 0


def verify_artifacts(attempt_dir: Path, manifest: dict[str, object]) -> list[str]:
    issues = []
    expected = manifest.get("artifacts")
    if not isinstance(expected, dict):
        return ["attempt artifact manifest is missing"]
    try:
        actual = artifact_manifest(attempt_dir)
    except AttemptError as error:
        return [str(error)]
    if actual != expected:
        issues.append("attempt artifact manifest mismatch")
    return issues


def qualification(attempt_root: Path, runner_sha256: str, policy_sha256: str) -> dict[str, object]:
    attempts = []
    pre_epoch = []
    retention_issues = []
    for directory in sorted(attempt_root.iterdir()):
        if directory.is_symlink():
            retention_issues.append(f"attempt directory is a symlink: {directory.name}")
            continue
        if not directory.is_dir():
            continue
        manifest_path = directory / "attempt.json"
        if not manifest_path.is_file():
            files = sorted(
                str(path.relative_to(directory))
                for path in directory.rglob("*")
                if path.is_file()
            )
            pre_epoch.append(
                {
                    "attempt_directory": directory.name,
                    "classification": "LOGS_ONLY" if files else "EMPTY",
                    "files": files,
                }
            )
            continue
        try:
            manifest = read_json(manifest_path)
        except AttemptError as error:
            retention_issues.append(str(error))
            continue
        if (
            manifest.get("runner_sha256") != runner_sha256
            or manifest.get("policy_sha256") != policy_sha256
        ):
            pre_epoch.append(
                {
                    "attempt_directory": directory.name,
                    "classification": "DIFFERENT_EVIDENCE_EPOCH",
                    "files": ["attempt.json"],
                }
            )
            continue
        issues = verify_artifacts(directory, manifest)
        evidence_issues = manifest.get("evidence_issues")
        if evidence_issues:
            issues.append("attempt finalization evidence is inconsistent")
        if issues:
            retention_issues.extend(f"{directory.name}: {issue}" for issue in issues)
        attempts.append(
            {
                key: manifest.get(key)
                for key in (
                    "attempt_id",
                    "cold_start_id",
                    "started_at_utc",
                    "finished_at_utc",
                    "status",
                    "complete_matrix",
                    "matrix_verdict",
                )
            }
        )
    attempts.sort(key=lambda item: (str(item["started_at_utc"]), str(item["attempt_id"])))
    complete = [attempt for attempt in attempts if attempt["complete_matrix"] is True]
    selected = complete[:2]
    distinct = len({attempt["cold_start_id"] for attempt in selected}) == len(selected) == 2
    if retention_issues:
        status = "FAIL"
    elif len(selected) < 2:
        status = "PENDING"
    elif distinct and all(attempt["matrix_verdict"] == "PASS" for attempt in selected):
        status = "PASS"
    else:
        status = "FAIL"
    return {
        "schema": QUALIFICATION_SCHEMA,
        "status": status,
        "policy_sha256": policy_sha256,
        "runner_sha256": runner_sha256,
        "evidence_epoch": "exact-policy-and-runner-sha256",
        "attempts": attempts,
        "pre_epoch_attempt_directories": pre_epoch,
        "retention_issues": retention_issues,
        "all_epoch_attempts_retained": not retention_issues,
        "complete_matrices_required": 2,
        "complete_matrices_observed": len(complete),
        "selected_first_complete_matrices": [attempt["attempt_id"] for attempt in selected],
        "selection_rule": "chronological-first-two-complete-never-best-of-n",
        "distinct_cold_starts": distinct,
    }


def publish(attempt_dir: Path, stable_results: Path, document: dict[str, object]) -> None:
    stage = stable_results.parent / f".{stable_results.name}.staging-{time.time_ns()}"
    if stage.exists():
        raise AttemptError("stable-results staging path already exists")
    stage.mkdir()
    results = attempt_dir / "results"
    if results.is_dir():
        for source in results.iterdir():
            if source.is_symlink() or not source.is_file():
                raise AttemptError(f"result is not a regular file: {source}")
            shutil.copy2(source, stage / source.name)
    shutil.copy2(attempt_dir / "attempt.json", stage / "attempt.json")
    atomic_json(stage / "qualification-v3.json", document)
    if stable_results.exists():
        if stable_results.is_symlink() or not stable_results.is_dir():
            raise AttemptError("stable results is not a safe directory")
        shutil.rmtree(stable_results)
    stage.replace(stable_results)


def finalize(args: argparse.Namespace) -> int:
    attempt_root, attempt_dir, stable_results = checked_paths(
        args.attempt_root, args.attempt_dir, args.stable_results
    )
    manifest_path = attempt_dir / "attempt.json"
    manifest = read_json(manifest_path)
    if manifest.get("status") != "RUNNING":
        raise AttemptError("attempt was already finalized")
    policy_sha256, _ = sha256_file(args.policy)
    runner_sha256, _ = sha256_file(args.runner)
    if (
        manifest.get("policy_sha256") != policy_sha256
        or manifest.get("runner_sha256") != runner_sha256
    ):
        raise AttemptError("attempt policy or runner changed before finalization")
    status, complete, verdict = classify(attempt_dir / "results")
    snapshot_sha256 = None
    if args.snapshot_manifest and args.snapshot_manifest.is_file():
        snapshot_sha256, _ = sha256_file(args.snapshot_manifest)
    evidence_issues = []
    if complete and snapshot_sha256 is None:
        evidence_issues.append("complete matrix is not bound to a private snapshot manifest")
    if status == "PASS" and args.runner_exit_code != 0:
        evidence_issues.append("PASS matrix has a nonzero runner exit code")
    if status != "PASS" and args.runner_exit_code == 0:
        evidence_issues.append("non-PASS matrix has a zero runner exit code")
    if evidence_issues:
        complete = False
        verdict = None
        status = "FAIL"
    manifest.update(
        {
            "finished_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "runner_exit_code": args.runner_exit_code,
            "snapshot_manifest_sha256": snapshot_sha256,
            "status": status,
            "complete_matrix": complete,
            "matrix_verdict": verdict,
            "evidence_issues": evidence_issues,
            "artifacts": artifact_manifest(attempt_dir),
        }
    )
    atomic_json(manifest_path, manifest)
    document = qualification(attempt_root, runner_sha256, policy_sha256)
    assert stable_results is not None
    publish(attempt_dir, stable_results, document)
    return 0


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    common = argparse.ArgumentParser(add_help=False)
    common.add_argument("--attempt-root", type=Path, required=True)
    common.add_argument("--attempt-dir", type=Path, required=True)
    common.add_argument("--policy", type=Path, required=True)
    common.add_argument("--runner", type=Path, required=True)
    initialize_parser = subparsers.add_parser("initialize", parents=[common])
    initialize_parser.add_argument("--attempt-id", required=True)
    initialize_parser.add_argument("--cold-start-id", required=True)
    finalize_parser = subparsers.add_parser("finalize", parents=[common])
    finalize_parser.add_argument("--stable-results", type=Path, required=True)
    finalize_parser.add_argument("--snapshot-manifest", type=Path)
    finalize_parser.add_argument("--runner-exit-code", type=int, required=True)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    try:
        return initialize(args) if args.command == "initialize" else finalize(args)
    except (AttemptError, OSError) as error:
        print(f"attempt evidence error: {error}")
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
