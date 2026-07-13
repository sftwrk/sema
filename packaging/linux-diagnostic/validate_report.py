#!/usr/bin/env python3.12
"""Fail-closed validator for `sema.linux-container-diagnostic/v1` reports.

Enforces the schema documented in README.md exactly: unknown or missing
top-level keys, label/lane/platform/ELF-machine mismatches, undecoded or
wrong-architecture binaries, drifted archives or checksum ledgers, missing
honesty markers, or any fabricated runner identity fail validation. A report
that cannot be validated must not be cited anywhere.

Usage:
    validate_report.py <report.json> [--table]

Exit codes: 0 valid; 1 invalid (all problems listed); 2 usage/read error.
"""

from __future__ import annotations

import argparse
import json
import re
import sys
from datetime import datetime
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from lanes import (
    APPLICATIONS,
    LANES,
    OS_PRETTY_SUBSTRING,
    PYTHON_PREFIX,
    RUSTC_SEMVER,
    SCHEMA,
)

HEX64 = re.compile(r"[0-9a-f]{64}\Z")
HEX40 = re.compile(r"[0-9a-f]{40}\Z")
GATE_ID = re.compile(r"[a-z0-9_]+\Z")
TOP_LEVEL_KEYS = {
    "schema",
    "label",
    "lane",
    "hosted_runner_evidence",
    "claims",
    "generated_at",
    "driver",
    "docker",
    "source",
    "toolchain",
    "time_bound_seconds",
    "status",
    "status_cause",
    "gates",
    "binaries",
    "archives",
    "checksum_ledger",
    "durations",
}
GATE_KEYS = {
    "id",
    "description",
    "command",
    "status",
    "exit_code",
    "duration_seconds",
    "detail",
}
FORBIDDEN_KEYS = {"runner", "runner_id", "runner_name", "runner_label"}
TOOLCHAIN_KEYS = {
    "rustup",
    "rustc",
    "cargo",
    "python",
    "rustc_semver",
    "host_triple",
    "container_uname_machine",
    "os_pretty_name",
}


class Problems:
    def __init__(self):
        self.items: list[str] = []

    def add(self, message: str) -> None:
        self.items.append(message)

    def expect(self, condition: bool, message: str) -> bool:
        if not condition:
            self.add(message)
        return condition


def is_iso_utc(value: object) -> bool:
    if not isinstance(value, str) or not value:
        return False
    try:
        parsed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    except ValueError:
        return False
    return parsed.tzinfo is not None


def nonempty_str(value: object) -> bool:
    return isinstance(value, str) and bool(value.strip())


def walk_forbidden_keys(node: object, path: str, problems: Problems) -> None:
    if isinstance(node, dict):
        for key, value in node.items():
            if key in FORBIDDEN_KEYS:
                problems.add(
                    f"{path}.{key}: forbidden key — a container diagnostic "
                    "must never carry a runner identity"
                )
            walk_forbidden_keys(value, f"{path}.{key}", problems)
    elif isinstance(node, list):
        for index, value in enumerate(node):
            walk_forbidden_keys(value, f"{path}[{index}]", problems)


def validate(report: dict) -> Problems:
    problems = Problems()
    if not isinstance(report, dict):
        problems.add("report must be a JSON object")
        return problems
    keys = set(report)
    if keys != TOP_LEVEL_KEYS:
        missing = sorted(TOP_LEVEL_KEYS - keys)
        unknown = sorted(keys - TOP_LEVEL_KEYS)
        problems.add(f"top-level keys drifted: missing={missing} unknown={unknown}")
        return problems

    problems.expect(report["schema"] == SCHEMA, f"schema must be {SCHEMA!r}")
    lane_name = report["lane"]
    if not problems.expect(
        lane_name in LANES, f"lane must be one of {sorted(LANES)}"
    ):
        return problems
    lane = LANES[lane_name]
    problems.expect(
        report["label"] == lane["label"],
        f"label must be {lane['label']!r} for lane {lane_name}",
    )
    problems.expect(
        report["hosted_runner_evidence"] is False,
        "hosted_runner_evidence must be literal false",
    )

    claims = report["claims"]
    if problems.expect(
        isinstance(claims, dict) and set(claims) == {"is", "is_not"},
        "claims must be an object with exactly {is, is_not}",
    ):
        for side in ("is", "is_not"):
            entries = claims[side]
            problems.expect(
                isinstance(entries, list)
                and entries
                and all(nonempty_str(entry) for entry in entries),
                f"claims.{side} must be a nonempty list of nonempty strings",
            )
        if isinstance(claims.get("is_not"), list):
            problems.expect(
                any(
                    isinstance(entry, str) and "hosted-runner" in entry
                    for entry in claims["is_not"]
                ),
                "claims.is_not must explicitly disclaim hosted-runner evidence",
            )

    problems.expect(
        is_iso_utc(report["generated_at"]),
        "generated_at must be an ISO-8601 timestamp with timezone",
    )

    driver = report["driver"]
    if problems.expect(
        isinstance(driver, dict)
        and set(driver) == {"script", "host_os", "host_arch"},
        "driver must have exactly {script, host_os, host_arch}",
    ):
        for key in driver:
            problems.expect(
                nonempty_str(driver[key]), f"driver.{key} must be nonempty"
            )

    docker = report["docker"]
    docker_keys = {
        "server_version",
        "server_os",
        "server_arch",
        "operating_system",
        "platform_requested",
        "network",
        "run_name",
        "image",
    }
    if problems.expect(
        isinstance(docker, dict) and set(docker) == docker_keys,
        f"docker must have exactly {sorted(docker_keys)}",
    ):
        problems.expect(
            docker["server_os"] == "linux", "docker.server_os must be linux"
        )
        problems.expect(
            docker["server_arch"] == "arm64",
            "docker.server_arch must be arm64 (native daemon, both lanes)",
        )
        problems.expect(
            docker["platform_requested"] == lane["platform"],
            f"docker.platform_requested must be {lane['platform']!r}",
        )
        for key in ("server_version", "operating_system", "network", "run_name"):
            problems.expect(
                nonempty_str(docker[key]), f"docker.{key} must be nonempty"
            )
        image = docker["image"]
        image_keys = {"reference", "id", "base_reference", "base_digest"}
        if image is None:
            problems.expect(
                report["status"] == "skipped",
                "docker.image may be null only when the lane was skipped "
                "before an image existed",
            )
        elif problems.expect(
            isinstance(image, dict) and set(image) == image_keys,
            f"docker.image must have exactly {sorted(image_keys)}",
        ):
            problems.expect(
                nonempty_str(image["reference"]),
                "docker.image.reference must be nonempty",
            )
            problems.expect(
                isinstance(image["id"], str)
                and image["id"].startswith("sha256:")
                and HEX64.fullmatch(image["id"][7:]) is not None,
                "docker.image.id must be sha256:<64 hex>",
            )
            problems.expect(
                image["base_reference"] == "ubuntu:22.04",
                "docker.image.base_reference must be ubuntu:22.04",
            )
            digest = image["base_digest"]
            problems.expect(
                isinstance(digest, str)
                and "@sha256:" in digest
                and HEX64.fullmatch(digest.rsplit("@sha256:", 1)[1]) is not None,
                "docker.image.base_digest must be a repo@sha256:<64 hex> digest",
            )

    source = report["source"]
    source_keys = {
        "repo_root",
        "commit",
        "dirty_files",
        "cargo_lock_sha256",
        "copy_path",
        "file_count",
        "total_bytes",
        "exclusions",
        "copied_at",
    }
    if problems.expect(
        isinstance(source, dict) and set(source) == source_keys,
        f"source must have exactly {sorted(source_keys)}",
    ):
        problems.expect(
            isinstance(source["commit"], str)
            and HEX40.fullmatch(source["commit"]) is not None,
            "source.commit must be a 40-hex commit id",
        )
        problems.expect(
            isinstance(source["dirty_files"], int) and source["dirty_files"] >= 0,
            "source.dirty_files must be a non-negative integer",
        )
        problems.expect(
            isinstance(source["cargo_lock_sha256"], str)
            and HEX64.fullmatch(source["cargo_lock_sha256"]) is not None,
            "source.cargo_lock_sha256 must be 64 hex",
        )
        problems.expect(
            nonempty_str(source["repo_root"]) and nonempty_str(source["copy_path"]),
            "source.repo_root and source.copy_path must be nonempty",
        )
        problems.expect(
            isinstance(source["file_count"], int) and source["file_count"] > 0,
            "source.file_count must be a positive integer",
        )
        problems.expect(
            isinstance(source["total_bytes"], int) and source["total_bytes"] > 0,
            "source.total_bytes must be a positive integer",
        )
        problems.expect(
            isinstance(source["exclusions"], list)
            and source["exclusions"]
            and all(nonempty_str(entry) for entry in source["exclusions"]),
            "source.exclusions must be a nonempty list of nonempty strings",
        )
        problems.expect(
            is_iso_utc(source["copied_at"]),
            "source.copied_at must be an ISO-8601 timestamp with timezone",
        )

    status = report["status"]
    problems.expect(
        status in {"complete", "partial", "skipped"},
        "status must be complete|partial|skipped",
    )
    cause = report["status_cause"]
    if status == "complete":
        problems.expect(cause is None, "status_cause must be null when complete")
    else:
        problems.expect(
            nonempty_str(cause),
            "status_cause must be a nonempty string when not complete",
        )

    toolchain = report["toolchain"]
    if toolchain is None:
        problems.expect(
            status != "complete",
            "toolchain may be null only when the run did not complete",
        )
    elif problems.expect(
        isinstance(toolchain, dict) and set(toolchain) == TOOLCHAIN_KEYS,
        f"toolchain must have exactly {sorted(TOOLCHAIN_KEYS)}",
    ):
        problems.expect(
            toolchain["rustc_semver"] == RUSTC_SEMVER,
            f"toolchain.rustc_semver must be {RUSTC_SEMVER!r}",
        )
        problems.expect(
            toolchain["host_triple"] == lane["triple"],
            f"toolchain.host_triple must be {lane['triple']!r}",
        )
        problems.expect(
            toolchain["container_uname_machine"] == lane["uname_machine"],
            f"toolchain.container_uname_machine must be "
            f"{lane['uname_machine']!r}",
        )
        problems.expect(
            isinstance(toolchain["python"], str)
            and toolchain["python"].startswith(PYTHON_PREFIX),
            f"toolchain.python must start with {PYTHON_PREFIX!r}",
        )
        problems.expect(
            isinstance(toolchain["os_pretty_name"], str)
            and OS_PRETTY_SUBSTRING in toolchain["os_pretty_name"],
            f"toolchain.os_pretty_name must contain {OS_PRETTY_SUBSTRING!r}",
        )
        for key in ("rustup", "rustc", "cargo"):
            problems.expect(
                nonempty_str(toolchain[key]), f"toolchain.{key} must be nonempty"
            )

    problems.expect(
        isinstance(report["time_bound_seconds"], int)
        and report["time_bound_seconds"] > 0,
        "time_bound_seconds must be a positive integer",
    )

    gates = report["gates"]
    gate_status: dict[str, str] = {}
    if problems.expect(isinstance(gates, list), "gates must be a list"):
        if status == "complete":
            problems.expect(
                bool(gates), "gates must be nonempty when status is complete"
            )
        for index, gate in enumerate(gates):
            label = f"gates[{index}]"
            if not problems.expect(
                isinstance(gate, dict) and set(gate) == GATE_KEYS,
                f"{label} must have exactly {sorted(GATE_KEYS)}",
            ):
                continue
            problems.expect(
                isinstance(gate["id"], str)
                and GATE_ID.fullmatch(gate["id"]) is not None,
                f"{label}.id must be snake_case",
            )
            problems.expect(
                gate["id"] not in gate_status, f"{label}.id duplicated"
            )
            problems.expect(
                gate["status"] in {"PASS", "FAIL", "SKIP"},
                f"{label}.status must be PASS|FAIL|SKIP",
            )
            problems.expect(
                nonempty_str(gate["description"]) and nonempty_str(gate["command"]),
                f"{label} description/command must be nonempty",
            )
            exit_code = gate["exit_code"]
            problems.expect(
                exit_code is None or isinstance(exit_code, int),
                f"{label}.exit_code must be int or null",
            )
            if gate["status"] == "SKIP":
                problems.expect(
                    exit_code is None, f"{label}: SKIP requires null exit_code"
                )
                problems.expect(
                    isinstance(gate["detail"], str)
                    and gate["detail"].startswith(("cascade:", "time-bound:")),
                    f"{label}: SKIP detail must state cascade: or time-bound:",
                )
                if status == "complete":
                    problems.expect(
                        gate["detail"].startswith("cascade:"),
                        f"{label}: a complete run cannot contain "
                        "time-bound skips",
                    )
            problems.expect(
                isinstance(gate["duration_seconds"], (int, float))
                and gate["duration_seconds"] >= 0,
                f"{label}.duration_seconds must be >= 0",
            )
            problems.expect(
                isinstance(gate["detail"], str), f"{label}.detail must be a string"
            )
            gate_status[gate["id"]] = gate["status"]

    binaries = report["binaries"]
    binary_names = set()
    if problems.expect(isinstance(binaries, list), "binaries must be a list"):
        for index, binary in enumerate(binaries):
            label = f"binaries[{index}]"
            keys = {"name", "sha256", "size_bytes", "elf", "asserted_machine"}
            if not problems.expect(
                isinstance(binary, dict) and set(binary) == keys,
                f"{label} must have exactly {sorted(keys)}",
            ):
                continue
            problems.expect(
                binary["name"] in {app[1] for app in APPLICATIONS},
                f"{label}.name must be a release binary name",
            )
            problems.expect(
                binary["name"] not in binary_names, f"{label}.name duplicated"
            )
            binary_names.add(binary["name"])
            problems.expect(
                isinstance(binary["sha256"], str)
                and HEX64.fullmatch(binary["sha256"]) is not None,
                f"{label}.sha256 must be 64 hex",
            )
            problems.expect(
                isinstance(binary["size_bytes"], int) and binary["size_bytes"] > 0,
                f"{label}.size_bytes must be positive",
            )
            problems.expect(
                binary["asserted_machine"] is True,
                f"{label}.asserted_machine must be literal true",
            )
            elf = binary["elf"]
            elf_keys = {"class", "data", "machine_value", "machine_name"}
            if problems.expect(
                isinstance(elf, dict) and set(elf) == elf_keys,
                f"{label}.elf must have exactly {sorted(elf_keys)}",
            ):
                problems.expect(
                    elf["class"] == 2 and elf["data"] == 1,
                    f"{label}.elf must record ELF64 little-endian",
                )
                problems.expect(
                    elf["machine_value"] == lane["elf_machine_value"]
                    and elf["machine_name"] == lane["elf_machine_name"],
                    f"{label}.elf machine must be decoded as "
                    f"{lane['elf_machine_value']} ({lane['elf_machine_name']})",
                )
    for binary, gate_id in (("sema", "elf_machine_sema"), ("sema-lsp", "elf_machine_sema_lsp")):
        if gate_status.get(gate_id) == "PASS":
            problems.expect(
                binary in binary_names,
                f"gate {gate_id} passed but binaries[] lacks {binary}",
            )

    archives = report["archives"]
    archive_digests: dict[str, str] = {}
    if problems.expect(isinstance(archives, list), "archives must be a list"):
        expected_names = {
            f"{package}-{lane['triple']}.tar.xz": binary
            for package, binary in APPLICATIONS
        }
        for index, archive in enumerate(archives):
            label = f"archives[{index}]"
            keys = {"name", "sha256", "size_bytes", "members", "member_check"}
            if not problems.expect(
                isinstance(archive, dict) and set(archive) == keys,
                f"{label} must have exactly {sorted(keys)}",
            ):
                continue
            name = archive["name"]
            if not problems.expect(
                name in expected_names,
                f"{label}.name must be one of {sorted(expected_names)}",
            ):
                continue
            problems.expect(
                name not in archive_digests, f"{label}.name duplicated"
            )
            problems.expect(
                isinstance(archive["sha256"], str)
                and HEX64.fullmatch(archive["sha256"]) is not None,
                f"{label}.sha256 must be 64 hex",
            )
            problems.expect(
                isinstance(archive["size_bytes"], int)
                and archive["size_bytes"] > 0,
                f"{label}.size_bytes must be positive",
            )
            root = name.removesuffix(".tar.xz")
            problems.expect(
                archive["members"]
                == [root, f"{root}/README.md", f"{root}/{expected_names[name]}"],
                f"{label}.members must be exactly the member-bound inventory",
            )
            problems.expect(
                archive["member_check"] == "PASS",
                f"{label}.member_check must be PASS",
            )
            if isinstance(archive["sha256"], str):
                archive_digests[name] = archive["sha256"]
    for package, _binary in APPLICATIONS:
        gate_id = f"package_archive_{package.replace('-', '_')}"
        if gate_status.get(gate_id) == "PASS":
            problems.expect(
                f"{package}-{lane['triple']}.tar.xz" in archive_digests,
                f"gate {gate_id} passed but archives[] lacks {package}",
            )

    ledger = report["checksum_ledger"]
    if gate_status.get("checksum_ledger") == "PASS":
        ledger_keys = {"file", "sha256", "entries"}
        if problems.expect(
            isinstance(ledger, dict) and set(ledger) == ledger_keys,
            f"checksum_ledger must have exactly {sorted(ledger_keys)}",
        ):
            problems.expect(
                ledger["file"] == "sha256.sum",
                "checksum_ledger.file must be sha256.sum",
            )
            problems.expect(
                isinstance(ledger["sha256"], str)
                and HEX64.fullmatch(ledger["sha256"]) is not None,
                "checksum_ledger.sha256 must be 64 hex",
            )
            problems.expect(
                ledger["entries"] == archive_digests,
                "checksum_ledger.entries must bind exactly the recorded "
                "archives and digests",
            )
    else:
        problems.expect(
            ledger is None,
            "checksum_ledger must be null unless its gate passed",
        )

    durations = report["durations"]
    duration_keys = {"image_build_seconds", "gates_seconds"}
    if problems.expect(
        isinstance(durations, dict) and set(durations) == duration_keys,
        f"durations must have exactly {sorted(duration_keys)}",
    ):
        for key in duration_keys:
            problems.expect(
                isinstance(durations[key], (int, float)) and durations[key] >= 0,
                f"durations.{key} must be >= 0",
            )

    walk_forbidden_keys(report, "report", problems)
    return problems


def print_table(report: dict) -> None:
    print(
        f"lane={report.get('lane')} label={report.get('label')} "
        f"status={report.get('status')} "
        f"hosted_runner_evidence={report.get('hosted_runner_evidence')}"
    )
    docker = report.get("docker") or {}
    image = docker.get("image") or {}
    print(
        f"daemon={docker.get('server_os')}/{docker.get('server_arch')} "
        f"v{docker.get('server_version')} "
        f"platform={docker.get('platform_requested')} "
        f"base={image.get('base_digest')}"
    )
    source = report.get("source") or {}
    print(
        f"commit={source.get('commit')} dirty_files={source.get('dirty_files')} "
        f"cargo_lock={str(source.get('cargo_lock_sha256'))[:16]}…"
    )
    print(f"{'gate':<36} {'status':<6} {'exit':<5} {'seconds':>9}  detail")
    for gate in report.get("gates", []):
        exit_code = gate.get("exit_code")
        print(
            f"{gate.get('id', '?'):<36} {gate.get('status', '?'):<6} "
            f"{'-' if exit_code is None else exit_code:<5} "
            f"{gate.get('duration_seconds', 0):>9.1f}  "
            f"{str(gate.get('detail', ''))[:90]}"
        )


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--table", action="store_true")
    args = parser.parse_args()
    try:
        report = json.loads(args.report.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        print(f"cannot read report: {error}", file=sys.stderr)
        return 2
    problems = validate(report)
    if args.table:
        print_table(report)
    if problems.items:
        print(f"INVALID: {args.report}", file=sys.stderr)
        for item in problems.items:
            print(f"  - {item}", file=sys.stderr)
        return 1
    print(f"VALID: {args.report} conforms to {SCHEMA}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
