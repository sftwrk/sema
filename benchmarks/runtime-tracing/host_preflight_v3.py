#!/usr/bin/env python3
"""Fail-closed controlled-host preflight for the v3 performance matrix."""

import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import subprocess
import time


SCHEMA = "sema.runtime-tracing-host-preflight/v3"
MAX_OUTPUT_BYTES = 64 * 1024
COMMAND_TIMEOUT_PADDING_S = 15


def canonical_json(value: object) -> str:
    return json.dumps(value, ensure_ascii=True, separators=(",", ":"), sort_keys=True)


def run_command(command: list[str], timeout_s: int = 15) -> dict[str, object]:
    try:
        result = subprocess.run(command, capture_output=True, timeout=timeout_s)
    except (OSError, subprocess.TimeoutExpired) as error:
        return {"command": command, "returncode": None, "output": "", "error": str(error)}
    output = result.stdout + result.stderr
    if len(output) > MAX_OUTPUT_BYTES:
        return {
            "command": command,
            "returncode": result.returncode,
            "output": output[:MAX_OUTPUT_BYTES].decode(errors="replace"),
            "error": f"output exceeds {MAX_OUTPUT_BYTES} bytes",
        }
    return {
        "command": command,
        "returncode": result.returncode,
        "output": output.decode(errors="replace"),
        "error": None,
    }


def value_after(text: str, marker: str) -> str | None:
    for line in text.splitlines():
        if marker in line:
            return line.split(marker, 1)[1].strip()
    return None


def percent_before(text: str, marker: str) -> float | None:
    for line in reversed(text.splitlines()):
        if marker not in line:
            continue
        prefix = line.split(marker, 1)[0].rstrip()
        token = prefix.rsplit(None, 1)[-1].rstrip("%,")
        try:
            return float(token)
        except ValueError:
            return None
    return None


def integer_after(text: str, marker: str) -> int | None:
    value = value_after(text, marker)
    if value is None:
        return None
    token = value.lstrip("= ").split(None, 1)[0].rstrip(".")
    try:
        return int(token)
    except ValueError:
        return None


def swap_used_bytes(text: str) -> int | None:
    value = value_after(text, "used =")
    if value is None:
        return None
    token = value.split(None, 1)[0]
    multipliers = {"K": 1024, "M": 1024**2, "G": 1024**3}
    try:
        return int(float(token[:-1]) * multipliers[token[-1]])
    except (KeyError, ValueError):
        return None


def power_mode_value(text: str, name: str) -> int | None:
    in_ac_profile = False
    for line in text.splitlines():
        stripped = line.strip()
        if stripped.endswith("Power:"):
            in_ac_profile = stripped == "AC Power:"
            continue
        fields = stripped.split()
        if in_ac_profile and fields and fields[0] == name:
            try:
                return int(fields[-1])
            except (IndexError, ValueError):
                return None
    return None


def power_mode_state(text: str) -> tuple[bool | None, bool | None]:
    unified = power_mode_value(text, "powermode")
    if unified is not None:
        return unified == 1, unified == 2
    low = power_mode_value(text, "lowpowermode")
    high = power_mode_value(text, "highpowermode")
    return (
        None if low is None else low != 0,
        None if low is None or high is None else low == 0 and high == 1,
    )


def collect_host(policy: dict[str, object]) -> dict[str, object]:
    window_s = policy["cpu_idle_window_s"]
    assert isinstance(window_s, int) and window_s > 0
    commands = {
        "hardware_model": run_command(["sysctl", "hw.model"]),
        "os_product_version": run_command(["sw_vers", "-productVersion"]),
        "os_build_version": run_command(["sw_vers", "-buildVersion"]),
        "power": run_command(["pmset", "-g", "batt"]),
        "power_mode": run_command(["pmset", "-g", "custom"]),
        "thermal": run_command(["pmset", "-g", "therm"]),
        "memory_pressure": run_command(["sysctl", "vm.memory_pressure"]),
        "swap_before": run_command(["sysctl", "vm.swapusage"]),
        "vm_before": run_command(["vm_stat"]),
        "cpu_window": run_command(
            ["top", "-l", "2", "-n", "0", "-s", str(window_s)],
            window_s + COMMAND_TIMEOUT_PADDING_S,
        ),
        "swap_after": run_command(["sysctl", "vm.swapusage"]),
        "vm_after": run_command(["vm_stat"]),
    }
    logical_cpus = os.cpu_count() or 0
    load_1m = os.getloadavg()[0]
    identity = {
        "system": platform.system(),
        "architecture": platform.machine(),
        "hardware_model": value_after(str(commands["hardware_model"]["output"]), "hw.model:"),
        "os_product_version": str(commands["os_product_version"]["output"]).strip(),
        "os_build_version": str(commands["os_build_version"]["output"]).strip(),
    }
    return {
        "recorded_at_epoch_s": time.time(),
        **identity,
        "identity_sha256": hashlib.sha256(canonical_json(identity).encode()).hexdigest(),
        "logical_cpus": logical_cpus,
        "load_average_1m": load_1m,
        "load_per_logical_cpu_1m": load_1m / logical_cpus if logical_cpus else None,
        "commands": commands,
    }


def evaluate_host(host: dict[str, object], policy: dict[str, object]) -> list[str]:
    issues = []
    commands = host.get("commands")
    if not isinstance(commands, dict):
        return ["host command evidence is missing"]
    for name, evidence in commands.items():
        if (
            not isinstance(evidence, dict)
            or evidence.get("returncode") != 0
            or evidence.get("error")
        ):
            issues.append(f"{name} probe failed")
    if host.get("system") != "Darwin" or host.get("architecture") != "arm64":
        issues.append("runner is not native Darwin arm64")
    load = host.get("load_per_logical_cpu_1m")
    if (
        not isinstance(load, (int, float))
        or isinstance(load, bool)
        or load > policy["load_per_logical_cpu_1m_max"]
    ):
        issues.append("one-minute load per logical CPU exceeds policy")
    outputs = {
        name: evidence.get("output", "") if isinstance(evidence, dict) else ""
        for name, evidence in commands.items()
    }
    if "AC Power" not in outputs.get("power", ""):
        issues.append("power source is not AC")
    low_power, high_power = power_mode_state(outputs.get("power_mode", ""))
    if low_power is not False:
        issues.append("low-power mode is enabled or unavailable")
    if policy.get("power_mode") == "performance" and high_power is not True:
        issues.append("high-power performance mode is disabled or unavailable")
    thermal = outputs.get("thermal", "").lower()
    if "no thermal warning" not in thermal:
        issues.append("nominal thermal state is not proven")
    for limit in ("CPU_Speed_Limit", "Scheduler_Limit", "Available_CPUs"):
        value = integer_after(outputs.get("thermal", ""), limit)
        if value is not None and value <= 0:
            issues.append(f"thermal {limit} is not nominal")
    idle = percent_before(outputs.get("cpu_window", ""), "idle")
    if idle is None or idle < policy["cpu_idle_min_pct"]:
        issues.append("CPU idle percentage is below policy")
    if integer_after(outputs.get("memory_pressure", ""), "vm.memory_pressure:") != 0:
        issues.append("memory pressure is not normal")
    for field in ("hardware_model", "os_product_version", "os_build_version"):
        if not host.get(field):
            issues.append(f"exact host identity field is unavailable: {field}")
    identity = {
        field: host.get(field)
        for field in (
            "system",
            "architecture",
            "hardware_model",
            "os_product_version",
            "os_build_version",
        )
    }
    expected_identity = hashlib.sha256(canonical_json(identity).encode()).hexdigest()
    if host.get("identity_sha256") != expected_identity:
        issues.append("exact host identity digest mismatch")
    swap_before = swap_used_bytes(outputs.get("swap_before", ""))
    swap_after = swap_used_bytes(outputs.get("swap_after", ""))
    if (
        swap_before is None
        or swap_after is None
        or swap_after - swap_before > policy["swap_growth_bytes_max"]
    ):
        issues.append("swap growth exceeds policy or is unavailable")
    pages_before = integer_after(outputs.get("vm_before", ""), "Pageouts:")
    pages_after = integer_after(outputs.get("vm_after", ""), "Pageouts:")
    if (
        pages_before is None
        or pages_after is None
        or pages_after - pages_before > policy["pageout_growth_pages_max"]
    ):
        issues.append("pageout growth exceeds policy or is unavailable")
    return sorted(set(issues))


def load_policy(path: Path) -> dict[str, object]:
    value = json.loads(path.read_text())
    host = value.get("controlled_host_preconditions") if isinstance(value, dict) else None
    if not isinstance(host, dict):
        raise ValueError("controlled_host_preconditions is missing")
    return host


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--policy", type=Path, required=True)
    parser.add_argument("--json-out", type=Path, required=True)
    args = parser.parse_args()
    issues = []
    host = {}
    try:
        policy = load_policy(args.policy)
        host = collect_host(policy)
        issues = evaluate_host(host, policy)
    except (OSError, ValueError, KeyError, TypeError, AssertionError) as error:
        issues = [f"preflight could not be evaluated: {error}"]
    document = {
        "schema": SCHEMA,
        "status": "PASS" if not issues else "INVALID",
        "policy_sha256": (
            hashlib.sha256(args.policy.read_bytes()).hexdigest() if args.policy.is_file() else None
        ),
        "host": host,
        "issues": issues,
    }
    args.json_out.parent.mkdir(parents=True, exist_ok=True)
    args.json_out.write_text(json.dumps(document, indent=2, sort_keys=True) + "\n")
    print(f"host preflight: {document['status']}")
    for issue in issues:
        print(f"- {issue}")
    return 0 if not issues else 1


if __name__ == "__main__":
    raise SystemExit(main())
