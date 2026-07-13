#!/usr/bin/env python3.12
"""Assemble the final `sema.linux-container-diagnostic/v1` report for one lane.

Merges the in-container fragment (or, when the container died, its incremental
`gates.jsonl` backup) with the driver-collected Docker daemon facts, source
snapshot identity, and host facts. The result is the single machine-readable
artifact for the lane; `validate_report.py` then enforces the documented
schema fail-closed.

The assembler never invents results: a missing fragment yields an explicit
`partial`/`skipped` report with a recorded cause, and the honesty block
(`hosted_runner_evidence: false` + claims) is stamped unconditionally.
"""

from __future__ import annotations

import argparse
import json
import sys
from datetime import datetime, timezone
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lanes import LANES, SCHEMA


def utc_now() -> str:
    return (
        datetime.now(timezone.utc)
        .isoformat(timespec="seconds")
        .replace("+00:00", "Z")
    )


def load_json(path: Path) -> dict:
    with path.open(encoding="utf-8") as stream:
        return json.load(stream)


def claims(lane_name: str) -> dict:
    lane = LANES[lane_name]
    if lane["cpu_emulated"]:
        executor = (
            "a cpu-emulated linux/amd64 container (Rosetta/QEMU beneath a "
            "native linux/arm64 Docker daemon); results may understate "
            "native behavior and carry the cpu-emulated-diagnostic label"
        )
    else:
        executor = (
            "a native-architecture linux/arm64 ubuntu:22.04 container on a "
            "local Docker Engine daemon (no CPU emulation)"
        )
    return {
        "is": [
            f"a Linux container diagnostic executed by {executor}",
            "locked-source release-build, smoke-test, example-gate, "
            "ELF-decoded packaging, installer-lifecycle, and checksum-ledger "
            "evidence that de-risks the ubuntu-22.04 hosted release lane",
        ],
        "is_not": [
            "hosted-runner qualifying evidence: it does not satisfy the "
            "required macos-arm64 / linux-x86_64 / windows-x86_64 "
            "hosted-runner matrix and must never be presented as such",
            "a runner identity: no hosted runner name is claimed or "
            "fabricated; the executor is a local Docker container",
            "promotion evidence: no conformance or scientific-conformance "
            "row may cite this report as shipping/platform evidence",
        ],
    }


def gates_from_jsonl(path: Path) -> list[dict]:
    gates = []
    with path.open(encoding="utf-8") as stream:
        for line in stream:
            line = line.strip()
            if line:
                gates.append(json.loads(line))
    return gates


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lane", required=True, choices=sorted(LANES))
    parser.add_argument("--out-dir", required=True, type=Path)
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--docker-facts", required=True, type=Path)
    parser.add_argument("--source-facts", required=True, type=Path)
    parser.add_argument("--driver-facts", required=True, type=Path)
    parser.add_argument("--time-bound", required=True, type=int)
    parser.add_argument(
        "--missing-cause",
        default="container terminated before finalizing its fragment",
        help="status cause when neither fragment nor gates.jsonl exists",
    )
    args = parser.parse_args()

    lane = LANES[args.lane]
    docker_facts = load_json(args.docker_facts)
    source_facts = load_json(args.source_facts)
    driver_facts = load_json(args.driver_facts)

    fragment_path = args.out_dir / "container-report.json"
    jsonl_path = args.out_dir / "gates.jsonl"
    fetch_path = args.out_dir / "fetch-gate.json"

    toolchain = None
    binaries: list[dict] = []
    archives: list[dict] = []
    checksum_ledger = None
    if fragment_path.is_file():
        fragment = load_json(fragment_path)
        if fragment.get("lane") != args.lane:
            print(
                f"fragment lane {fragment.get('lane')!r} != {args.lane!r}",
                file=sys.stderr,
            )
            return 1
        gates = fragment["gates"]
        status = fragment["status"]
        status_cause = fragment["status_cause"]
        toolchain = fragment["toolchain"]
        binaries = fragment["binaries"]
        archives = fragment["archives"]
        checksum_ledger = fragment["checksum_ledger"]
    elif jsonl_path.is_file():
        gates = gates_from_jsonl(jsonl_path)
        status = "partial"
        status_cause = args.missing_cause
    else:
        gates = []
        status = "skipped"
        status_cause = args.missing_cause

    if fetch_path.is_file():
        fetch_gate = load_json(fetch_path)["fetch_gate"]
        gates = [fetch_gate, *gates]

    durations = {
        "image_build_seconds": docker_facts.pop("image_build_seconds", 0),
        "gates_seconds": docker_facts.pop("gates_seconds", 0),
    }
    report = {
        "schema": SCHEMA,
        "label": lane["label"],
        "lane": args.lane,
        "hosted_runner_evidence": False,
        "claims": claims(args.lane),
        "generated_at": utc_now(),
        "driver": driver_facts,
        "docker": docker_facts,
        "source": source_facts,
        "toolchain": toolchain,
        "time_bound_seconds": args.time_bound,
        "status": status,
        "status_cause": status_cause,
        "gates": gates,
        "binaries": binaries,
        "archives": archives,
        "checksum_ledger": checksum_ledger,
        "durations": durations,
    }
    args.report.parent.mkdir(parents=True, exist_ok=True)
    args.report.write_text(
        json.dumps(report, indent=2, sort_keys=True) + "\n", encoding="utf-8"
    )
    print(f"assembled {args.report} (status={status})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
